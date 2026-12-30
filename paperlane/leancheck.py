"""Does a paper's Lean project build? Checked by running `lake build` on a clean machine.

`plan` picks the repositories to check, `run` clones one and builds it (in a workflow job
with no write access, because the build runs the authors' code), and `record` validates
the results and stores them in data/lean.json. `annotate` adds them to the stored days
before rendering. A build that passes but reports `sorry` is never called a full pass.
"""

import hashlib
import json
import os
import re
import shutil
import subprocess
import tempfile
import time
import tomllib
from datetime import datetime, timedelta, timezone
from pathlib import Path

from . import report_store, signals

STATUSES = ("builds", "sorry", "fails", "timeout", "error")
COMMIT_RE = re.compile(r"[0-9a-f]{40}")
REPO_RE = re.compile(r"^(?!\.{1,2}/)[A-Za-z0-9_.-]{1,100}/(?!\.{1,2}$)[A-Za-z0-9_.-]{1,100}$")
PATH_RE = re.compile(r"^(?:[A-Za-z0-9_.-]{1,100}/){0,8}[A-Za-z0-9_.-]{0,100}$")
# Older Lean quotes it as 'sorry' and newer Lean as `sorry`.
SORRY_RE = re.compile(r"declaration uses ['`]sorry['`]")
SORRY_AT_RE = re.compile(r"([^\s:]+\.lean):\d+:\d+: declaration uses ['`]sorry['`]")


def challenge_module(proj):
    """(module name, theorem names) of the Palomar challenge in comparator.json, or (None, [])."""
    try:
        comp = json.loads((Path(proj) / "comparator.json").read_text())
        mod = comp["challenge_module"]
        names = comp.get("theorem_names") or []
    except (OSError, ValueError, KeyError, TypeError):
        return None, []
    if not isinstance(mod, str) or not re.fullmatch(r"[\w.]+", mod) or not isinstance(names, list):
        return None, []
    return mod, names


# Files that conventionally hold statements only, with sorry on purpose, as in Palomar's challenge
# format. The solution lives in other modules, so these sorries are not gaps in the proofs.
STATEMENT_NAMES = {"challenge", "statement", "statements", "challengestatement", "challengestatements"}
THEOREM_RE = re.compile(r"^\s*(?:@\[[^\]]*\]\s*)?(?:private\s+|protected\s+)?(?:theorem|lemma)\s", re.M)


def nested_challenges(proj):
    """Match comparator modules to their actual source paths under Lake srcDir."""
    root = Path(proj)
    try:
        config = tomllib.loads((root / "lakefile.toml").read_text())
    except (OSError, ValueError):
        return
    libraries = config.get("lean_lib", [])
    if not isinstance(libraries, list):
        return
    seen = set()
    for lib in libraries:
        folder = lib.get("srcDir") if isinstance(lib, dict) else None
        if not isinstance(folder, str) or not folder or Path(folder).is_absolute() or ".." in Path(folder).parts:
            continue
        src = root / folder
        if src in seen or not src.is_dir() or not src.resolve().is_relative_to(root.resolve()):
            continue
        seen.add(src)
        for file in src.rglob("comparator.json"):
            if not file.resolve().is_relative_to(src.resolve()) or any(part.startswith(".") for part in file.relative_to(root).parts):
                continue
            try:
                metadata = json.loads(file.read_text())
            except (OSError, ValueError):
                continue
            if not isinstance(metadata, dict):
                continue
            mod, names = challenge_module(file.parent)
            solution = metadata.get("solution_module")
            if (not mod or not names or not isinstance(solution, str) or not MODULE_RE.fullmatch(solution)
                    or solution == mod or not MODULE_RE.fullmatch(mod)):
                continue
            statement = src / (mod.replace(".", "/") + ".lean")
            proof = src / (solution.replace(".", "/") + ".lean")
            if (statement.parent != file.parent or not statement.is_file() or not proof.is_file()
                    or not all(p.resolve().is_relative_to(src.resolve()) for p in (statement, proof))):
                continue
            yield statement.relative_to(root).as_posix(), mod, solution, names


def statement_files(proj):
    """Project-relative paths of statements-only files: the Palomar challenge module from
    comparator.json, and conventionally named files whose theorem bodies are all placeholders.

    Returns {path: allowed sorry count}, where the count is the number of theorem statements
    the file has (comparator.json's theorem_names for the Palomar module).
    """
    proj = Path(proj)
    found = {path: len(names) for path, _, _, names in nested_challenges(proj)}
    mod, names = challenge_module(proj)
    if mod:
        found[mod.replace(".", "/") + ".lean"] = len(names)
    try:
        for f in proj.rglob("*.lean"):
            rel = f.relative_to(proj)
            if f.stem.lower() not in STATEMENT_NAMES or any(part.startswith(".") or part in ("lake-packages", "build") for part in rel.parts):
                continue
            key = rel.as_posix()
            if key not in found:
                # A file named Statements.lean may contain the final proofs.
                # With no explicit comparator, err on the side of inspecting it.
                text = f.read_text(errors="replace")
                statements = THEOREM_RE.split(text)[1:]
                if statements and all(part.count(":=") == 1 and re.search(r":=\s*(?:by\s+)?sorry\s*(?:--[^\n]*)?(?:\n\s*end(?:\s+[\w.]+)?\s*)*\Z", part)
                                      for part in statements):
                    found[key] = len(statements)
    except OSError:
        pass
    return found


def challenge_sorries(proj, text):
    """Sorry warnings from statements-only files, which state theorems with sorry on purpose.

    They are set aside only when a file has no more of them than it has theorem statements
    (or than comparator.json lists theorems), so a project cannot hide real gaps by naming
    its main file Challenge.
    """
    total = 0
    counts = {}
    for f in SORRY_AT_RE.findall(text):
        f = re.sub(r"^(\./)+", "", f)
        counts[f] = counts.get(f, 0) + 1
    for path, allowed in statement_files(proj).items():
        n = counts.get(path, 0)
        if n <= allowed:
            total += n
    return total


# A repository that was checked once is checked again only when a new version of a paper links it.
RECHECK_AFTER = timedelta(days=7)
MAX_PER_RUN = 20
# A project with a new commit on its default branch is built again, at most this many per run,
# and not within a day of its last check, so the history follows the project as it changes.
UPDATES_PER_RUN = 6
HEXAGON_PER_RUN = 6
HEXAGON_FEED_PER_RUN = 16
EVIDENCE_PER_RUN = 2
HEAD_CHECKS_PER_RUN = 200
UPDATE_AFTER = timedelta(days=1)
DECL_KINDS = ("theorems", "definitions", "types", "axioms")
HISTORY_FIELDS = ("checked_at", "commit", "status", "sorries", "theorems", "declarations", "axiom_count",
                  "build_seconds", "lean_files", "lean_lines", "toolchain", "mathlib", "reviewed_at")
# The first build of each project stops at FIRST_MINUTES so the daily email is not held up.
# A project that runs out of time gets one longer build in a separate run, if it is new.
FIRST_MINUTES = 90
LONG_MINUTES = 300
LONG_WITHIN = timedelta(days=2)
# Files in which authors list the results their formalisation assumes without proving them.
ASSUMPTION_RE = re.compile(r"(?i)^(assumptions?|external[_-]?inputs?|hypotheses)(\.(md|json|txt|lean|toml|ya?ml))?$")
AXIOM_FILE_RE = re.compile(r"(?i)^axioms?(\.(md|json|txt|lean|toml|ya?ml))?$")
MAX_ASSUMPTION_FILES = 5
# Folders that keep old copies of a project, whose assumption files are no longer current.
OLD_DIRS = {"history", "archive", "archived", "old", "deprecated", "legacy"}


def current_paths(paths):
    return [p for p in paths if not any(part.lower() in OLD_DIRS for part in p.split("/")[:-1])]


def current_assumptions(paths):
    """Legacy AXIOMS files are reclassified on display, without rewriting past evidence."""
    return [p for p in current_paths(paths) if not AXIOM_FILE_RE.fullmatch(p.rsplit("/", 1)[-1])]


def current_axiom_files(r):
    return list(dict.fromkeys(p for p in current_paths((r.get("axiom_files") or []) + (r.get("assumptions") or []))
                              if AXIOM_FILE_RE.fullmatch(p.rsplit("/", 1)[-1])))

# Axioms every Lean proof may use. Anything else that a project's theorems depend on is reported.
STANDARD_AXIOMS = {"propext", "Classical.choice", "Quot.sound"}
# sorryAx is counted as sorry warnings, so it is not listed again as an axiom.
IGNORED_AXIOMS = STANDARD_AXIOMS | {"sorryAx"}
AXIOM_MINUTES = 20
MAX_SEPARATE_MODULES = 32
MAX_AXIOMS = 50
MAX_THEOREM_ROWS = 50
MAX_STATEMENT = 4000
MAX_THEOREM_AXIOMS = 100
MAX_HYPOTHESES = 30
MAX_MODULES = 3000
MODULE_RE = re.compile(r"^[A-Za-z_][A-Za-z0-9_']*(\.[A-Za-z_][A-Za-z0-9_']*)*$")
AXIOM_NAME_RE = re.compile(r"^[A-Za-z_][\w.'-]{0,200}$")


def project_modules(proj, lib_root=None):
    """Module names of the project's own compiled files, from its build library."""
    lib_root = lib_root or proj / ".lake" / "build" / "lib"
    mods = set()
    for lib in (lib_root / "lean", lib_root):
        if not lib.is_dir():
            continue
        for f in lib.rglob("*.olean"):
            name = ".".join(f.relative_to(lib).with_suffix("").parts)
            if MODULE_RE.match(name):
                mods.add(name)
        if mods:
            break
    return sorted(mods)


def axiom_script(modules, preferred=(), *, summary_only=False):
    """A Lean file that imports the project and prints every axiom its theorems rest on.

    It walks the constants used by each theorem declared in the project's own modules, with
    one shared visited set, which is what #print axioms does for one theorem at a time.
    """
    imports = "\n".join(f"import {m}" for m in modules)
    # Large List Name literals overflow the Lean code generator's recursion
    # limit. Split validated module identifiers at runtime instead.
    if len(modules) > 128:
        mods = f'({json.dumps(" ".join(modules))}.splitOn " ").map String.toName'
    else:
        mods = "([" + ", ".join(f"`{m}" for m in modules) + "] : List Name)"
    names = ", ".join(json.dumps(n, ensure_ascii=False) for n in preferred)
    selection = "author-prioritised" if preferred else "alphabetical"
    summary = f"""import Lean
{imports}
set_option maxRecDepth 4096 in
open Lean Elab Command in
#eval show CommandElabM Unit from do
  let env ← getEnv
  let mine : NameSet := ({mods}).foldl (fun s n => s.insert n) {{}}
  let names := env.header.moduleNames
  let mut stack : Array Name := #[]
  let mut authored : Array Name := #[]
  let mut thms := 0
  let mut dThm := 0
  let mut dDef := 0
  let mut dType := 0
  let mut dAx := 0
  for (n, ci) in env.constants.toList do
    if let some idx := env.getModuleIdxFor? n then
      if let some m := names[idx.toNat]? then
        if mine.contains m then
          if let .thmInfo _ := ci then
            stack := stack.push n
            thms := thms + 1
          -- Declarations the authors wrote, without the ones Lean generates.
          -- Only names with their own place in a source file count, which leaves out what Lean generates.
          if !n.isInternal && !isAuxRecursor env n && !isNoConfusion env n && (declRangeExt.find? env n).isSome then
            match ci with
            | .thmInfo _ =>
              dThm := dThm + 1
              authored := authored.push n
            | .defnInfo _ => dDef := dDef + 1
            | .opaqueInfo _ => dDef := dDef + 1
            | .inductInfo _ => dType := dType + 1
            | .axiomInfo _ => dAx := dAx + 1
            | _ => pure ()
  let mut seen : NameSet := {{}}
  let mut axs : NameSet := {{}}
  while true do
    match stack.back? with
    | none => break
    | some n =>
      stack := stack.pop
      if seen.contains n then continue
      seen := seen.insert n
      match env.find? n with
      | some (.axiomInfo _) => axs := axs.insert n
      | some ci =>
        let body : Option Expr := match ci with
          | .thmInfo v => some v.value
          | .defnInfo v => some v.value
          | .opaqueInfo v => some v.value
          | _ => none
        for m in ci.type.getUsedConstants do stack := stack.push m
        if let some e := body then
          for m in e.getUsedConstants do stack := stack.push m
      | none => pure ()
  IO.println s!"PAPERLANE_THEOREMS {{thms}}"
  IO.println s!"PAPERLANE_DECLS {{dThm}} {{dDef}} {{dType}} {{dAx}}"
  for a in axs.toList do
    IO.println s!"PAPERLANE_AXIOM {{a}}"
"""
    if summary_only:
        return summary
    return summary + f"""  -- Report each selected theorem separately.
  let sorted := authored.qsort (fun a b => a.toString < b.toString)
  let preferred : Array String := #[{names}]
  let ordered := sorted.filter (fun n => preferred.contains n.toString) ++ sorted.filter (fun n => !preferred.contains n.toString)
  IO.println "PAPERLANE_THEOREM_SELECTION {selection}"
  IO.println s!"PAPERLANE_THEOREM_TOTAL {{ordered.size}}"
  for n in ordered.extract 0 {MAX_THEOREM_ROWS} do
    try
      let some ci := env.find? n | continue
      let dependencies ← collectAxioms n
      let (statement, expanded) ← liftTermElabM do
        let fmt ← Meta.ppExpr ci.type
        let head ← Meta.whnf ci.type
        let unfolded ← Meta.ppExpr head
        pure (fmt.pretty, unfolded.pretty)
      let hypotheses ← liftTermElabM do
        Meta.forallTelescopeReducing ci.type fun xs _ => do
          let mut out : Array Json := #[]
          for x in xs do
            let localDecl ← x.fvarId!.getDecl
            if ← Meta.isProp localDecl.type then
              let ty ← Meta.ppExpr localDecl.type
              out := out.push (Json.mkObj [("name", toJson localDecl.userName.toString), ("type", toJson ty.pretty)])
          return out
      let row := Json.mkObj [("name", toJson n.toString), ("statement", toJson statement),
        ("expanded_statement", toJson expanded), ("axioms", toJson (dependencies.map Name.toString)), ("hypotheses", toJson hypotheses)]
      IO.println s!"PAPERLANE_THEOREM_ROW {{row.compress}}"
    catch _ =>
      -- One unprintable statement must not discard the dependency summary.
      IO.println "PAPERLANE_ROW_UNAVAILABLE"
  IO.println "PAPERLANE_THEOREM_DONE"
"""


def parse_axioms(text):
    """(theorem count, sorted non-standard axioms) from the script's output, or (None, None)."""
    m = re.search(r"PAPERLANE_THEOREMS (\d+)", text)
    if not m:
        return None, None
    axs = sorted({a for a in re.findall(r"PAPERLANE_AXIOM (\S+)", text) if a not in IGNORED_AXIOMS and AXIOM_NAME_RE.match(a)})
    return int(m.group(1)), axs[:MAX_AXIOMS]


def parse_declarations(text):
    """{"theorems", "definitions", "types", "axioms"} the authors declared, or None."""
    found = re.findall(r"PAPERLANE_DECLS (\d+) (\d+) (\d+) (\d+)", text)
    return dict(zip(DECL_KINDS, map(int, found[-1]))) if found else None


def code_size(proj, extra_dirs=()):
    """(Lean files, lines of Lean) in the project, without its downloaded dependencies."""
    seen, lines = set(), 0
    for directory in (proj, *extra_dirs):
        for f in directory.rglob("*.lean"):
            rel = f.relative_to(directory).parts
            if any(part in (".lake", "lake-packages") for part in rel[:-1]) or f.name in (".paperlane_axioms.lean", "lakefile.lean") or f.is_symlink():
                continue
            resolved = f.resolve()
            if resolved in seen:
                continue
            seen.add(resolved)
            with f.open("rb") as fh:
                lines += sum(1 for _ in fh)
    return len(seen), lines


# Why a build failed, in words a reader can act on. A missing lakefile and a Lean error mean
# very different things about a paper's code.
REASONS = {
    "setup": "the project is not set up to build",
    "dependencies": "a dependency could not be downloaded or resolved",
    "lean": "Lean reported errors in the project's own files",
    "other": "lake build failed for another reason",
}
LEAN_ERROR_RE = re.compile(r"(?m)(?:^error: [^\n]+?\.lean:\d+:\d+:|\.lean:\d+:\d+: error\b)")


def failure_reason(text):
    """(reason, number of Lean errors) for a failed lake build, from its output."""
    errors = len(LEAN_ERROR_RE.findall(text))
    if re.search(r"(?i)no configuration file|lakefile\.(lean|toml).{0,40}(not found|does not exist)|could not find .{0,20}lakefile|no such file or directory[^\n]*(?:\n\s*| )file: [^\n]+\.lean", text):
        return "setup", errors
    if re.search(r"(?i)error:.{0,200}(failed to clone|failed to fetch|could not resolve|git exited|external command 'git' exited|cloning|unknown package|package directory not found|manifest|dependency|revision)", text):
        return "dependencies", errors
    if errors:
        return "lean", errors
    return "other", 0


def build_error_lines(text, src=None):
    """Keep a small actionable excerpt of compiler errors and missing-file diagnostics."""
    text = re.sub(r"\x1b\[[0-?]*[ -/]*[@-~]", "", text)
    if src is not None:
        for root in {src.absolute(), src.resolve()}:
            text = text.replace(str(root) + "/", "")
    lines = text.splitlines()
    errors = []
    for i, line in enumerate(lines):
        if not re.search(r"(?i)\berror:|^fatal: unable to read tree \([a-f0-9]{40}\)", line):
            continue
        if i + 1 < len(lines) and lines[i + 1].strip().startswith("file:"):
            line += " " + lines[i + 1].strip()
        line = "".join(c for c in line if c.isprintable()).strip()[:300]
        if line and line not in errors:
            errors.append(line)
        if len(errors) == 6:
            break
    return errors


def mathlib_rev(manifest):
    """The Mathlib commit pinned in lake-manifest.json, or None when the project does not use Mathlib."""
    try:
        data = json.loads(Path(manifest).read_text())
    except (OSError, ValueError):
        return None
    for pkg in data.get("packages") or []:
        if isinstance(pkg, dict) and str(pkg.get("name", "")).lower() == "mathlib":
            rev = str(pkg.get("rev") or "")
            return rev if re.fullmatch(r"[0-9a-f]{7,40}", rev) else None
    return None


def check_axioms(proj, log, preferred=(), modules=None, lean_path=None, *, standalone=False):
    """Runs the axiom script inside the built project. Returns (theorems, axioms, note)."""
    # A Palomar challenge restates the solution's theorems under the same names, so importing
    # both would clash. Statements-only files are sorry by design, so they are left out of the check.
    skip = {p[:-5].replace("/", ".") for p in statement_files(proj)}
    compiled = project_modules(proj) if modules is None else modules
    for path, challenge, solution, _ in nested_challenges(proj):
        skip.discard(path[:-5].replace("/", "."))
        if solution in compiled:
            skip.add(challenge)
    mods = [m for m in compiled if m not in skip]
    if not mods:
        return None, None, "no compiled modules were found"
    script = proj / ".paperlane_axioms.lean"
    out = Path(log).parent / "axioms.log"
    command = [] if standalone else ["lake", "env"]
    if lean_path:
        command += ["env", "LEAN_PATH=" + lean_path]
    deadline = time.monotonic() + AXIOM_MINUTES * 60

    if len(mods) > MAX_MODULES:
        # A truncated import list would silently omit dependencies.
        out.write_text("")
        return None, None, f"Inspection skipped. {len(mods)} modules exceed the limit of {MAX_MODULES}."

    def inspect(group, *, summary_only=False):
        script.write_text(axiom_script(group, preferred, summary_only=summary_only))
        out.write_text("")
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            return None, ""
        code = sh([*command, "lean", script.name], cwd=proj, timeout=remaining, log=out)
        text = out.read_text(errors="replace")
        with open(log, "a") as f:
            f.write(text)
        return code, text

    code, text = inspect(mods)
    # Lean 4.8 lacks the per-declaration helper. The independent dependency
    # walk still works. Only accept a successful rerun within the same budget.
    if code and "unknown identifier 'collectAxioms'" in text:
        code, text = inspect(mods, summary_only=True)
        summary = parse_axioms(text)
        if code == 0 and summary[0] is not None:
            return (*summary, "Project totals only. This Lean version lacks collectAxioms.")
        out.write_text("")
        return None, None, "the project totals check could not finish"
    summary = parse_axioms(text)
    if summary[0] is not None and (code == 0 or (code is None and "PAPERLANE_THEOREM_TOTAL " in text)):
        # Lean emits the project-wide dependencies before pretty-printing individual rows.
        return (*summary, "")
    # Standalone files may declare incompatible constants under the same name.
    # Each script counts only declarations owned by its target, never its imports.
    out.write_text("")
    if code is None:
        return None, None, f"the axiom check ran for more than {AXIOM_MINUTES} minutes"
    if not 2 <= len(mods) <= MAX_SEPARATE_MODULES:
        return None, None, "the axiom check could not run"
    parts = {}
    for module in mods:
        code, text = inspect([module])
        out.write_text("")
        if code != 0 or "PAPERLANE_THEOREM_DONE" not in text:
            return None, None, "the separate module checks did not all finish"
        parts[module] = text
    merged = combine_module_checks(parts, preferred)
    if merged is None:
        return None, None, "the separate module summaries were incomplete"
    out.write_text(merged)
    return (*parse_axioms(merged), f"Inspected {len(parts)} modules separately")


def combine_module_checks(parts, preferred):
    """Produce the same summary format as a joint run, retaining module identity."""
    inspected, total = 0, 0
    counts = dict.fromkeys(DECL_KINDS, 0)
    axioms, rows = set(), []
    for module, text in parts.items():
        thms, _ = parse_axioms(text)
        decls = parse_declarations(text)
        report = parse_theorem_report(text)
        if thms is None or not decls or not report or decls["theorems"] != report["total"]:
            return None
        inspected += thms
        total += report["total"]
        for key in counts:
            counts[key] += decls[key]
        axioms.update(re.findall(r"^PAPERLANE_AXIOM (\S+)$", text, re.M))
        rows.extend({**row, "module": module} for row in report["rows"])
    rows.sort(key=lambda row: (row["name"] not in preferred, row["name"], row["module"]))
    lines = [f"PAPERLANE_THEOREMS {inspected}", "PAPERLANE_DECLS " + " ".join(map(str, counts.values())),
             "PAPERLANE_MODULES " + " ".join(parts), f"PAPERLANE_THEOREM_TOTAL {total}"]
    if preferred:
        lines.append("PAPERLANE_THEOREM_SELECTION author-prioritised")
    lines.extend("PAPERLANE_AXIOM " + a for a in sorted(axioms))
    lines.extend("PAPERLANE_THEOREM_ROW " + json.dumps(row) for row in rows[:MAX_THEOREM_ROWS])
    return "\n".join([*lines, "PAPERLANE_THEOREM_DONE", ""])


def valid_evidence_text(value):
    """Reject ill-formed UTF-8 in data returned by a build job."""
    if not isinstance(value, str):
        return False
    try:
        value.encode("utf-8")
    except UnicodeEncodeError:
        return False
    return True


def clean_hypotheses(rows):
    if not isinstance(rows, list):
        return None
    return [{"name": h["name"][:300], "type": h["type"][:MAX_STATEMENT],
             "type_truncated": len(h["type"]) > MAX_STATEMENT or h.get("type_truncated") is True}
            for h in rows[:MAX_HYPOTHESES] if isinstance(h, dict) and valid_evidence_text(h.get("name"))
            and valid_evidence_text(h.get("type"))]


def clean_theorem_report(report):
    """Bound theorem evidence from an untrusted runner; null means it was not collected."""
    if not isinstance(report, dict) or not isinstance(report.get("rows"), list):
        return None
    total = bounded(report.get("total"), 10**7)
    if total is None:
        return None
    modules = report.get("separate_modules", [])
    if not isinstance(modules, list) or len(modules) > MAX_SEPARATE_MODULES or any(
            not isinstance(m, str) or len(m) > 300 or not MODULE_RE.fullmatch(m) for m in modules):
        return None
    rows, seen = [], set()
    for row in report["rows"][:MAX_THEOREM_ROWS]:
        if not isinstance(row, dict):
            continue
        name, statement, axioms = (row.get(k) for k in ("name", "statement", "axioms"))
        module = row.get("module") if modules else None
        if modules and module not in modules:
            continue
        if not valid_evidence_text(name) or not name.isprintable() or len(name) > 300 or (module, name) in seen:
            continue
        if not valid_evidence_text(statement) or not statement or not isinstance(axioms, list):
            continue
        if not all(valid_evidence_text(a) and a.isprintable() and len(a) <= 300 for a in axioms):
            continue
        seen.add((module, name))
        axioms = sorted(set(axioms))
        expanded = row.get("expanded_statement")
        if not valid_evidence_text(expanded) or not expanded or (expanded == statement and not row.get("expanded_statement_truncated")):
            expanded = None
        rows.append({"name": name, **({"module": module} if module else {}), "statement": statement[:MAX_STATEMENT],
                     "expanded_statement": expanded[:MAX_STATEMENT] if expanded else None,
                     "expanded_statement_truncated": bool(expanded and (len(expanded) > MAX_STATEMENT or row.get("expanded_statement_truncated") is True)),
                     "statement_truncated": len(statement) > MAX_STATEMENT or row.get("statement_truncated") is True,
                     "axioms": axioms[:MAX_THEOREM_AXIOMS],
                     "axioms_truncated": len(axioms) > MAX_THEOREM_AXIOMS or row.get("axioms_truncated") is True,
                     "hypotheses": clean_hypotheses(row.get("hypotheses")),
                     "hypotheses_truncated": row.get("hypotheses_truncated") is True or (isinstance(row.get("hypotheses"), list) and len(row["hypotheses"]) > MAX_HYPOTHESES)})
    if total < len(rows):
        return None
    expanded_collected = report.get("expanded_types_collected")
    if not isinstance(expanded_collected, bool):
        expanded_collected = bool(report["rows"]) and all(isinstance(row, dict) and "expanded_statement" in row for row in report["rows"])
    return {"total": total, **({"separate_modules": modules} if modules else {}), "selection": "author-prioritised" if report.get("selection") == "author-prioritised" else "alphabetical", "rows": rows,
            "expanded_types_collected": expanded_collected,
            "complete": report.get("complete") is True and len(rows) == total}


def parse_theorem_report(text):
    """Read the structured output, retaining partial results if the check times out."""
    m = re.search(r"^PAPERLANE_THEOREM_TOTAL (\d+)$", text, re.M)
    if not m:
        return None
    rows = []
    for line in text.splitlines():
        if line.startswith("PAPERLANE_THEOREM_ROW "):
            try:
                rows.append(json.loads(line.removeprefix("PAPERLANE_THEOREM_ROW ")))
            except ValueError:
                continue
    modules = re.search(r"^PAPERLANE_MODULES (.+)$", text, re.M)
    return clean_theorem_report({"total": int(m.group(1)), "rows": rows,
                                 "separate_modules": modules.group(1).split() if modules else [],
                                 "selection": "author-prioritised" if "PAPERLANE_THEOREM_SELECTION author-prioritised" in text else "alphabetical",
                                 "complete": "PAPERLANE_THEOREM_DONE" in text})


def theorem_report_from(log):
    path = Path(log).parent / "axioms.log"
    return parse_theorem_report(path.read_text(errors="replace")) if path.is_file() else None


MANIFEST_NAME = "paperlane.json"
CURATED_DOCUMENTATION = Path(__file__).resolve().parent.parent / "data" / "lean-documentation.json"
MAX_MANIFEST_BYTES = 128 * 1024
PAPER_ID_RE = re.compile(r"(?:[0-9]{4}\.[0-9]{4,5}|[a-zA-Z.-]+/[0-9]{7})")
HEXAGON_ID_RE = re.compile(r"[0-9]{4}\.[0-9]{5}")


def manifest_text(value, limit):
    return value if isinstance(value, str) and 0 < len(value) <= limit and value.isprintable() else None


MAX_MAPPING_RESULTS = 200


def clean_mappings(papers):
    """Validate author-supplied correspondence without inferring mathematical equivalence."""
    if not isinstance(papers, list):
        return None
    mappings, seen = [], set()
    remaining = MAX_MAPPING_RESULTS
    for paper in papers[:MAX_THEOREM_ROWS]:
        if not isinstance(paper, dict) or not isinstance(paper.get("results"), list):
            continue
        source, pid, version = (paper.get(k) for k in ("source", "id", "version"))
        if not isinstance(pid, str) or not ((source == "arxiv" and PAPER_ID_RE.fullmatch(pid)) or
                                           (source == "hexagon" and HEXAGON_ID_RE.fullmatch(pid))):
            continue
        if not isinstance(version, int) or isinstance(version, bool) or not 1 <= version <= 10000:
            continue
        key = (source, pid, version)
        if key in seen:
            continue
        seen.add(key)
        results = []
        for result in paper["results"][:remaining]:
            if not isinstance(result, dict):
                continue
            label = manifest_text(result.get("label"), 200)
            declaration = manifest_text(result.get("declaration"), 300)
            if not label or not declaration:
                continue
            source_path = result.get("source_path")
            if (not isinstance(source_path, str) or not PATH_RE.fullmatch(source_path)
                    or not source_path.endswith(".lean") or any(part in (".", "..") for part in source_path.split("/"))):
                source_path = None
            line = result.get("source_line")
            if not source_path or not isinstance(line, int) or isinstance(line, bool) or not 1 <= line <= 10**7:
                line = None
            results.append({"label": label, "declaration": declaration, "note": manifest_text(result.get("note"), 1000),
                            "source_path": source_path, "source_line": line})
        remaining -= len(results)
        reference = paper.get("reference")
        if not isinstance(reference, str) or not PATH_RE.fullmatch(reference) or ".." in reference.split("/"):
            reference = None
        origin = "repository-documentation" if paper.get("origin") == "repository-documentation" and reference else "manifest"
        mappings.append({"source": source, "id": pid, "version": version, "results": results,
                         "origin": origin, "reference": reference, "scope": manifest_text(paper.get("scope"), 3000)})
        if remaining == 0:
            break
    return mappings


def read_manifest(src, proj):
    """Read a bounded opt-in manifest from the project root, then repository root."""
    for folder in dict.fromkeys((proj, src)):
        path = folder / MANIFEST_NAME
        try:
            if path.is_symlink() or not path.is_file() or path.stat().st_size > MAX_MANIFEST_BYTES:
                continue
            data = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        if isinstance(data, dict) and type(data.get("schema")) is int and data["schema"] == 1:
            return data
    return {}


def documented_project(repo, commit, path=CURATED_DOCUMENTATION):
    """Use public project documentation only at the revision where it was read."""
    if not commit:
        return {}
    entry = load(path).get(repo)
    return entry if isinstance(entry, dict) and entry.get("commit") == commit else {}


NO_THEOREMS = "The build compiled modules, but inspection found no project theorem declarations. Check the proof target and project directory."


def proof_directory(repo, commit, default):
    """Select a reviewed proof folder instead of the template at a pinned revision."""
    config = documented_project(repo, commit)
    path = config.get("proof_directory")
    requirement = config.get("custom_build_requirement") or {}
    if (requirement.get("path") == default and isinstance(path, str) and PATH_RE.fullmatch(path)
            and not path.startswith("/") and not set(path.split("/")) & {"", ".", ".."}):
        return path
    return default


def documented_targets(repo, commit, project):
    """Reviewed default and additional Lake targets scoped to a single checkout."""
    config = documented_project(repo, commit).get("lake_build") or {}
    targets = config.get("targets")
    if config.get("path") != project or not isinstance(targets, list) or not 1 <= len(targets) <= 100:
        return []
    return targets if all(isinstance(t, str) and MODULE_RE.fullmatch(t) for t in targets) else []


def custom_build_recipe(repo, commit, project):
    """Use only a Paperlane-reviewed recipe for the exact source and project directory."""
    entry = load(CURATED_DOCUMENTATION).get(repo, {})
    if not commit or (commit != entry.get("commit") and commit not in entry.get("additional_recipe_commits", [])):
        return None
    recipe = entry.get("custom_build")
    if not isinstance(recipe, dict) or recipe.get("path") != project or recipe.get("scope") not in ("full", "partial"):
        return None
    commands, modules = recipe.get("commands"), recipe.get("modules")
    if not isinstance(commands, list) or not 1 <= len(commands) <= 10 or not all(
        isinstance(command, list) and 1 <= len(command) <= 100 and all(isinstance(arg, str) and 0 < len(arg) <= 300 for arg in command)
        for command in commands
    ):
        return None
    if not isinstance(modules, list) or not 1 <= len(modules) <= MAX_MODULES or not all(isinstance(m, str) and MODULE_RE.fullmatch(m) for m in modules):
        return None
    if recipe.get("source_root", "") not in ("", "lean"):
        return None
    root, pattern = recipe.get("output_root"), recipe.get("objects")
    if not isinstance(root, str) or not root or not PATH_RE.fullmatch(root) or any(p in (".", "..") for p in root.split("/")):
        return None
    if not isinstance(pattern, str) or (pattern != root and not pattern.startswith(root + "/")) or not re.fullmatch(r"[A-Za-z0-9_./*-]+", pattern) or any(p in (".", "..", "**") for p in pattern.split("/")) or pattern.count("*") > 1:
        return None
    if not all(isinstance(recipe.get(key), str) and recipe[key] for key in ("description", "reference")):
        return None
    return recipe


def custom_build_requirement(repo, commit, project):
    """A documented build process that the current checker cannot reproduce yet."""
    note = documented_project(repo, commit).get("custom_build_requirement")
    if isinstance(note, dict) and note.get("path") == project and all(isinstance(note.get(k), str) and note[k] for k in ("description", "reference")):
        return {"description": note["description"], "reference": note["reference"]}
    return None


def custom_build_summary(recipe, outcome, verified):
    """Keep reviewed recipe metadata alongside the observed compiler results."""
    verified = [module for module in recipe["modules"] if module in verified]
    if outcome not in ("passed", "failed") or (outcome == "passed" and len(verified) != len(recipe["modules"])):
        outcome = "incomplete"
    return {"scope": recipe["scope"], "outcome": outcome, "description": recipe["description"],
            "reference": recipe["reference"], "commands": recipe["commands"],
            "verified_modules": verified, "expected_modules": len(recipe["modules"])}


def documented_mappings(repo, commit, path=CURATED_DOCUMENTATION):
    return clean_mappings(documented_project(repo, commit, path).get("papers"))


def mapped_declarations(mappings, proj=None):
    names = [result["declaration"] for paper in mappings or [] for result in paper["results"]]
    if proj is not None:
        _, theorem_names = challenge_module(proj)
        for _, _, _, mapped in nested_challenges(proj):
            theorem_names.extend(mapped)
        names += [n for n in theorem_names[:MAX_THEOREM_ROWS] if manifest_text(n, 300)]
    return list(dict.fromkeys(names))[:MAX_THEOREM_ROWS]


def declaration_source_url(r, row):
    """Return a checked-commit source location supplied by the mapping author."""
    from urllib.parse import quote
    path = row.get("source_path")
    commit = r.get("commit")
    if not path or not isinstance(commit, str) or not COMMIT_RE.fullmatch(commit):
        return None
    line = row.get("source_line")
    return f"https://github.com/{r['repo']}/blob/{commit}/{quote(path)}" + (f"#L{line}" if line else "")


def paper_mapping(r, source, pid, version):
    """Author mappings with a separate, machine-observed declaration lookup status."""
    report = r.get("theorem_report") or {}
    names = [row["name"] for row in report.get("rows", [])]

    def observed(name):
        if not report or (report.get("separate_modules") and (not report["complete"] or names.count(name) > 1)):
            return None
        return name in names
    matches = []
    mappings = r.get("paper_mappings")
    if mappings is None:
        mappings = documented_mappings(r["repo"], r.get("commit"))
    for m in mappings or []:
        if (m["source"], m["id"]) != (source, pid):
            continue
        matches.append({**m, "current_version": m["version"] == version,
                        "results": [{**row, "declaration_found": observed(row["declaration"]),
                                     "source_url": declaration_source_url(r, row)} for row in m["results"]]})
    return sorted(matches, key=lambda m: (not m["current_version"], -m["version"]))


INPUT_STATUSES = {"assumed", "proved", "retired", "derived", "unknown"}
MAX_EXTERNAL_INPUTS = 100


def input_status(status):
    if status in INPUT_STATUSES:
        return status
    if status.startswith("retired_"):
        return "retired"
    if status == "proved_in_project_not_an_external_assumption":
        return "proved"
    if status == "derived_from_recorded_inputs":
        return "derived"
    if (status.startswith(("consumed_explicit_", "precise_unproved_", "explicit_independent_"))
            or status in {"conditional_transfer_hypothesis", "independent_single_stage_interfaces_implemented"}):
        return "assumed"
    return "unknown"


def clean_external_inputs(rows):
    """Only author-reported input statuses, distinct from Lean's observed axioms."""
    if not isinstance(rows, list):
        return None
    result = []
    for row in rows[:MAX_EXTERNAL_INPUTS]:
        if not isinstance(row, dict):
            continue
        label = manifest_text(row.get("label") or row.get("id"), 200)
        raw = manifest_text(row.get("author_status") or row.get("status"), 200)
        if not label or not raw:
            continue
        path = row.get("catalogue")
        if not isinstance(path, str) or not PATH_RE.fullmatch(path) or ".." in path.split("/"):
            path = None
        result.append({"label": label, "status": input_status(raw), "author_status": raw,
                       "catalogue": path, "declaration": manifest_text(row.get("declaration"), 300),
                       "reference": manifest_text(row.get("reference"), 500), "note": manifest_text(row.get("note"), 1000)})
    return result


def documented_inputs(repo, commit, path=CURATED_DOCUMENTATION):
    return clean_external_inputs(documented_project(repo, commit, path).get("external_inputs"))


def current_external_inputs(r):
    inputs = r.get("external_inputs")
    return documented_inputs(r["repo"], r.get("commit")) if inputs is None else inputs


def external_inputs(src, manifest_data, paths):
    """Prefer the opt-in manifest; also support structured EXTERNAL_INPUTS.json catalogues."""
    if "external_inputs" in manifest_data:
        return clean_external_inputs(manifest_data["external_inputs"])
    rows = []
    for name in paths:
        if name.rsplit("/", 1)[-1].lower() not in {"external_inputs.json", "external-inputs.json"}:
            continue
        path = src / name
        try:
            if path.is_symlink() or path.stat().st_size > MAX_MANIFEST_BYTES:
                continue
            data = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        if isinstance(data, list):
            rows.extend({**row, "catalogue": name} for row in data[:MAX_EXTERNAL_INPUTS] if isinstance(row, dict))
    return clean_external_inputs(rows) if rows else None


def sorry_dependency_from(log):
    path = Path(log).parent / "axioms.log"
    if not path.is_file():
        return None
    text = path.read_text(errors="replace")
    if re.search(r"^PAPERLANE_AXIOM sorryAx$", text, re.M):
        return True
    return False if "PAPERLANE_THEOREM_TOTAL " in text else None


def declarations_from(log):
    """The declaration counts the axiom script printed into the build log, if it ran."""
    path = Path(log).parent / "axioms.log"
    return parse_declarations(path.read_text(errors="replace")) if path.is_file() else None


# A check that could not run (a download failed, or the machine crashed) is tried this many times in all.
MAX_TRIES = 3


def now():
    return datetime.now(timezone.utc).replace(microsecond=0)


def iso(dt):
    return dt.isoformat().replace("+00:00", "Z")


def example_directory(path):
    return any(part.lower() in {"demo", "demos", "example", "examples", "sample", "samples", "test", "tests", "harness", "tutorial", "templates", "docs"} for part in path.split("/"))


def project_dir(lean_paths, hint=None):
    """Prefer a directory containing both the toolchain and a Lake configuration."""
    groups = {}
    for p in lean_paths:
        directory, _, name = p.rpartition("/")
        if PATH_RE.fullmatch(directory) and ".." not in directory.split("/"):
            groups.setdefault(directory, set()).add(name)
    complete = [d for d, names in groups.items() if "lean-toolchain" in names and names.intersection({"lakefile.lean", "lakefile.toml"})]
    toolchains = [d for d, names in groups.items() if "lean-toolchain" in names]
    choices = complete or toolchains or list(groups)
    if hint:
        matching = [d for d in choices if d == hint or (d and hint.startswith(d + "/"))]
        if matching:
            return max(matching, key=len)
        # A paper often links to a result directory containing a nested Lean project.
        nested = [d for d in choices if d.startswith(hint + "/")]
        if not nested:
            return "" if "" in choices else None
        choices = nested
    return min(choices, key=lambda d: (example_directory(d), d.count("/") if d else -1, d)) if choices else ""


def linked_project(check):
    """Resolve the planned directory from explicit paper-link metadata, including old records."""
    detail = {**signals.github_link_details(check.get("discovery_url") or ""), **check}
    if detail.get("revision_unresolved") and not detail.get("linked_revision"):
        return None
    paths = detail.get("lean_paths") or []
    hint = detail.get("project_hint")
    root = project_dir(paths, hint)
    if root and not (hint and (hint == root or hint.startswith(root + "/"))):
        # A repository can host many unrelated papers. Don't assign the
        # alphabetically first sibling to a paper with no identifying link.
        prefix = hint + "/" if hint else ""
        for path in paths:
            sibling, _, file = path.rpartition("/")
            if (file == "lean-toolchain" and sibling.startswith(prefix)
                    and sibling != root and not sibling.startswith(root + "/")
                    and not example_directory(sibling)
                    and any(sibling + "/" + f in paths for f in ("lakefile.toml", "lakefile.lean"))):
                return None
    return root


def linked_result(check, results):
    """A repository badge belongs to a paper only when its explicit link matches the build."""
    result = results.get(check.get("project_key", check["repo"]))
    if not result:
        return None
    detail = {**signals.github_link_details(check.get("discovery_url") or ""), **check}
    revision = detail.get("linked_revision")
    if detail.get("revision_unresolved") and not revision:
        return None
    if revision and result.get("commit") != revision and not (result["status"] == "error" and result.get("requested_commit") == revision):
        return None
    # Apply the planner's ambiguity rule to historical observations too.
    # A successful sibling build cannot establish which paper it checked.
    path = linked_project(detail)
    if path is None or (detail.get("project_hint") and path != (result.get("path") or "")):
        return None
    return result


def canonicalize(days, results):
    """Use the same repository spelling in both namespaces and in existing reports."""
    canonical = {repo.lower(): repo for repo in results}
    excluded = {}
    explicit = {}
    for day in days:
        for p in day["papers"]:
            ident = (p.get("source", "hexagon" if day.get("source") == "hexagon" else "arxiv"), p["id"], p.get("version", 1))
            excluded.setdefault(ident, set()).update((p.get("signals") or {}).get("excluded_github", []))
            for link in (p.get("signals") or {}).get("github", []):
                sha = link.get("linked_revision")
                if link.get("lean") and sha and COMMIT_RE.fullmatch(sha):
                    key = (ident, link["repo"].lower())
                    explicit.setdefault(key, {})[sha, linked_project(link)] = link
    for day in days:
        for p in day["papers"]:
            ident = (p.get("source", "hexagon" if day.get("source") == "hexagon" else "arxiv"), p["id"], p.get("version", 1))
            sig = p.get("signals") or {}
            checks = {}
            for g in sig.get("github", []):
                # A raw announcement and a later discovery can describe the
                # same paper version. Prefer a unique resolved pin to a bare URL.
                pins = explicit.get((ident, g["repo"].lower()), {})
                if len(pins) == 1:
                    resolved = next(iter(pins.values()))
                    url = g.get("discovery_url") or ""
                    bare = (not any(g.get(k) for k in ("linked_revision", "project_hint", "revision_unresolved"))
                            and not signals.github_link_details(url).get("project_hint"))
                    # Ingestion may predate resolution of this exact release URL.
                    same_tag = (g.get("revision_unresolved") and url and url == resolved.get("discovery_url"))
                    if bare or same_tag:
                        g = resolved
                if signals.unrelated(p, g["repo"], "hexagon" if ident[0] == "hexagon" else "arxiv"):
                    continue
                if g["repo"].lower() in excluded.get(ident, set()) and g.get("discovery") == "paper source or PDF":
                    continue
                repo = canonical.setdefault(g["repo"].lower(), g["repo"])
                old = checks.get(repo)
                if old is None or (g.get("lean") and not old.get("lean")):
                    checks[repo] = {**g, "repo": repo}
            if "github" in sig:
                sig["github"] = list(checks.values())
                sig["lean_repo"] = any(g.get("lean") for g in checks.values())
    return days


# Papers whose authors asked for a build check after the paper was listed, or before Paperlane existed.
# They are stored as one pseudo-day that feeds the Lean planner and the Lean pages, never the issues.
REGISTERED = Path(__file__).resolve().parent.parent / "data" / "registered.json"


def registered(path=REGISTERED):
    """The registered papers as a list with one day, or an empty list."""
    path = Path(path)
    if not path.exists():
        return []
    day = json.loads(path.read_text())
    return [day] if day.get("papers") else []


def load(path):
    return report_store.load(path)


def plan(days, results, when=None, force=(), limit=MAX_PER_RUN):
    """Repositories from these days that have no recent build result, in supplied order."""
    when = when or now()
    jobs = {}
    for day in days:
        for p in day["papers"]:
            for g in (p.get("signals") or {}).get("github", []):
                repo = g["repo"]
                if not g.get("lean") or repo in jobs:
                    continue
                old = results.get(repo)
                path = linked_project(g)
                if path is None:
                    continue
                moved_from_example = old and g.get("lean_paths") and example_directory(old.get("path") or "") and not example_directory(path)
                # A scoped success or known prerequisite cannot improve on a blind retry.
                custom = (old or {}).get("custom_build") or {}
                scoped = (old or {}).get("custom_build_requirement") or (
                    custom.get("scope") == "partial" and custom.get("outcome") == "passed")
                empty = (old and old.get("commit") and old.get("path", "") == path
                         and (old.get("detail") or "").startswith(("no Lean source files", "lake build did not compile any project Lean modules")))
                retry = old and old["status"] == "error" and not (scoped or empty) and old.get("tries", 1) < MAX_TRIES
                due = old is None or repo in force or moved_from_example or retry
                if old and old["status"] == "error" and not due and not old.get("commit"):
                    due = when - datetime.fromisoformat(old["checked_at"].replace("Z", "+00:00")) >= timedelta(days=30)
                if old and not due and (p.get("signals") or {}).get("new_version"):
                    due = (day["date"] > old["checked_at"][:10] and when - datetime.fromisoformat(old["checked_at"].replace("Z", "+00:00")) > RECHECK_AFTER)
                if due:
                    job = {"repo": repo, "path": path}
                    revision = g.get("linked_revision") or signals.github_link_details(
                        g.get("discovery_url") or "").get("linked_revision")
                    # A missing artifact or a failed checkout must never turn a
                    # pinned paper check into a build of the default branch.
                    if old and retry and old.get("requested_commit") and not revision:
                        revision = old["requested_commit"]
                        job["path"] = old.get("path") or ""
                    if isinstance(revision, str) and COMMIT_RE.fullmatch(revision):
                        job["revision"] = revision
                    jobs[repo] = job
    return list(jobs.values())[:limit]


def head_candidates(results, when=None, skip=(), limit=HEAD_CHECKS_PER_RUN):
    """Rotate through due repositories within the shared GitHub API request budget."""
    if limit <= 0:
        return []
    when = when or now()
    due = []
    for repo, r in results.items():
        if repo in skip or not r.get("commit"):
            continue
        checked = datetime.fromisoformat(r["checked_at"].replace("Z", "+00:00"))
        if when - checked >= (timedelta(days=7) if r["status"] in ("timeout", "error") else UPDATE_AFTER):
            due.append(repo)
    due.sort(key=str.lower)
    if len(due) <= limit:
        return due
    groups = (len(due) + limit - 1) // limit
    # Both the day and the hour move the selection, so a run at the same hour
    # on consecutive days does not get stuck on one part of the catalogue.
    group = (when.toordinal() + when.hour) % groups
    return due[group * limit:(group + 1) * limit]


def heads(repos, token=None):
    """The newest commit on each repository's default branch, from the GitHub API."""
    import urllib.error
    import urllib.request
    from . import USER_AGENT
    out = {}
    for repo in sorted(repos):
        headers = {"User-Agent": USER_AGENT, "Accept": "application/vnd.github.sha"}
        if token:
            headers["Authorization"] = f"Bearer {token}"
        try:
            with urllib.request.urlopen(urllib.request.Request(f"https://api.github.com/repos/{repo}/commits/HEAD", headers=headers), timeout=30) as r:
                sha = r.read().decode().strip()
        except urllib.error.HTTPError as e:
            if e.code == 429 or (e.code == 403 and e.headers.get("X-RateLimit-Remaining") == "0"):
                print("  GitHub API rate limit reached; leaving the remaining head checks for another run")
                break
            print(f"  could not read the newest commit of {repo}: {e}")
            continue
        except (urllib.error.URLError, TimeoutError, ValueError) as e:
            print(f"  could not read the newest commit of {repo}: {e}")
            continue
        if re.fullmatch(r"[0-9a-f]{40}", sha):
            out[repo] = sha
    return out


def refresh_layouts(jobs, results, heads_by_repo, token=None):
    """Re-resolve moved Lake roots on changed branches and setup retries."""
    cache = {}
    for job in jobs:
        repo = job["repo"]
        old = results.get(repo, {})
        if job.get("revision") or (old.get("requested_commit") and repo not in heads_by_repo):
            continue
        sha = heads_by_repo.get(repo)
        missing = old.get("status") == "error" and old.get("detail", "").startswith("no lean-toolchain")
        if not missing and (not sha or sha == old.get("commit")):
            continue
        tree = signals.lean_check(repo, cache, token, sha)
        if not tree.get("lean") or tree.get("incomplete_tree"):
            continue
        paths = tree["lean_paths"]
        roots = {p.rpartition("/")[0] for p in paths if p.endswith("lean-toolchain")
                 and any(p.removesuffix("lean-toolchain") + f in paths for f in ("lakefile.toml", "lakefile.lean"))}
        if job["path"] in roots or len(roots) != 1:
            continue
        root = roots.pop()
        if not PATH_RE.fullmatch(root) or len(root) > 200 or set(root.split("/")) & {".", ".."} or example_directory(root):
            continue
        # Avoid jumping between different projects in a multi-paper tree.
        if root and job["path"] and not (root.endswith("/" + job["path"]) or job["path"].endswith("/" + root)):
            continue
        job["path"] = root
        if sha:
            job["revision"] = sha


def plan_updates(results, head, when=None, skip=(), limit=UPDATES_PER_RUN):
    """Checked projects whose default branch has moved on since their last build, longest unchecked first.

    Timeouts and errors get a longer cooldown; changed commits remain eligible.
    """
    when = when or now()
    due = []
    for repo, r in results.items():
        if repo in skip or repo not in head or not r.get("commit") or head[repo] == r["commit"]:
            continue
        checked = datetime.fromisoformat(r["checked_at"].replace("Z", "+00:00"))
        if when - checked >= (timedelta(days=7) if r["status"] in ("timeout", "error") else UPDATE_AFTER):
            due.append((checked, {"repo": repo, "path": r.get("path") or ""}))
    due.sort(key=lambda x: x[0])
    return [j for _, j in due[:limit]]


def plan_hexagon(days, results, skip=(), force=(), limit=HEXAGON_PER_RUN):
    """Prioritise recent works while reserving part of each batch for the oldest backlog."""
    if limit <= 0:
        return []
    jobs = [j for j in plan(days, results, force=force, limit=None) if j["repo"] not in skip]
    jobs.sort(key=lambda j: j["repo"] not in force)
    backlog = limit // 4
    newest = jobs[:limit - backlog]
    older = list(reversed(jobs[len(newest):]))[:backlog]
    # Keep fresh and oldest slots. Reserve a middle slice for shared projects
    # only when all their links agree on one directory and revision.
    if limit < 5 or len(jobs) <= limit or force:
        return newest + older
    papers, targets = {}, {}
    for day in days:
        for paper in day["papers"]:
            for link in (paper.get("signals") or {}).get("github", []):
                repo = link["repo"]
                if repo in results or not link.get("lean"):
                    continue
                papers.setdefault(repo, set()).add(paper.get("id"))
                targets.setdefault(repo, set()).add((linked_project(link), link.get("linked_revision")))
    keep = newest[:len(newest) - limit // 5]
    taken = {job["repo"] for job in keep + older}
    pool = [j for j in jobs if j["repo"] not in taken]
    def priority(job):
        repo = job["repo"]
        return -len(papers[repo]) if len(targets.get(repo, ())) == 1 and len(papers[repo]) > 1 else 0
    return keep + sorted(pool, key=priority)[:len(newest)-len(keep)] + older


def plan_evidence(results, skip=(), limit=EVIDENCE_PER_RUN):
    """Gradually enrich old successful builds that predate the new report format."""
    old = [r for repo, r in results.items() if repo not in skip and r["status"] in ("builds", "sorry")
           and ("theorem_report" not in r or "external_inputs" not in r
                or ((r.get("theorem_report") or {}).get("rows") and not r["theorem_report"].get("expanded_types_collected")))]
    old.sort(key=lambda r: (not bool(current_assumptions(r.get("assumptions") or []) or current_axiom_files(r)),
                            r.get("checked_at") or "", r["repo"]))
    return [{"repo": r["repo"], "path": r.get("path") or "",
             **({"revision": r["requested_commit"]} if r.get("requested_commit") else {})}
            for r in old[:max(0, limit)]]


def long_retry_due(job, result):
    """Recheck an automatic long retry against the latest published result."""
    if not result or result.get("status") != "timeout" or result.get("long_tried"):
        return False
    if (result.get("minutes") or FIRST_MINUTES) >= LONG_MINUTES:
        return False
    if result.get("path") and result["path"] != job.get("path", ""):
        return False
    return result.get("requested_commit") == job.get("revision")


def plan_long(days, results, when=None, force=()):
    """New results that ran out of time at the first limit, plus any forced repositories."""
    when = when or now()
    paths = {}
    for day in days:
        for p in day["papers"]:
            for g in (p.get("signals") or {}).get("github", []):
                if g.get("lean"):
                    paths.setdefault(g["repo"], project_dir(g.get("lean_paths") or []))
    jobs = []
    for repo, r in sorted(results.items()):
        recent = when - datetime.fromisoformat(r["checked_at"].replace("Z", "+00:00")) <= LONG_WITHIN
        first = r["status"] == "timeout" and (r.get("minutes") or FIRST_MINUTES) < LONG_MINUTES
        if repo in force or (first and recent and not r.get("long_tried")):
            job = {"repo": repo, "path": r.get("path") or paths.get(repo, "")}
            if r.get("requested_commit"):
                job["revision"] = r["requested_commit"]
            jobs.append(job)
    return jobs[:MAX_PER_RUN]


def assumption_files(src, pattern=ASSUMPTION_RE):
    """Paths, relative to the repository, of author-supplied input or axiom documentation."""
    found = []
    for root, dirs, files in os.walk(src):
        dirs[:] = sorted(d for d in dirs if not d.startswith(".") and d not in ("build", "node_modules") and d.lower() not in OLD_DIRS)
        for name in sorted(files):
            if pattern.fullmatch(name):
                found.append(os.path.relpath(os.path.join(root, name), src).replace(os.sep, "/"))
    found.sort(key=lambda f: (f.count("/"), f))
    return found[:MAX_ASSUMPTION_FILES]


# The author's own verification report: a folder such as verification/ or comparator-report/, or a file
# such as VERIFICATION.md. Paperlane links to it from the build page and does not read it.
REPORT_DIR_RE = re.compile(r"(?i)^(verifications?|verification[-_]reports?|comparator([-_ ]?(reports?|receipts?|results?))?|audit|reports?)$")
REPORT_FILE_RE = re.compile(r"(?i)^(verification|comparator[-_]?report|audit[-_]?report)\.(md|pdf|txt)$")
MAX_REPORTS = 3


def report_paths(src):
    """Paths, relative to the repository, of the author's own verification reports (a folder or a file)."""
    found = []
    for root, dirs, files in os.walk(src):
        rel = os.path.relpath(root, src)
        depth = 0 if rel == "." else rel.count(os.sep) + 1
        dirs[:] = sorted(d for d in dirs if not d.startswith(".") and d not in ("build", "node_modules") and d.lower() not in OLD_DIRS and depth < 2)
        for d in dirs:
            if REPORT_DIR_RE.match(d):
                found.append(os.path.relpath(os.path.join(root, d), src).replace(os.sep, "/"))
        for name in sorted(files):
            if REPORT_FILE_RE.match(name):
                found.append(os.path.relpath(os.path.join(root, name), src).replace(os.sep, "/"))
    found.sort(key=lambda f: (f.count("/"), f))
    return found[:MAX_REPORTS]


def sh_retry(cmd, tries=3, wait=30, **kw):
    """sh() again after a pause when a download fails, since Lean's servers sometimes refuse a connection."""
    for i in range(tries):
        code = sh(cmd, **kw)
        if code == 0 or i == tries - 1:
            return code
        time.sleep(wait * (i + 1))


def sh(cmd, cwd=None, timeout=None, log=None):
    """Run a command, appending its output to `log`. Returns the exit code, or None on timeout."""
    with open(log, "a") if log else open(os.devnull, "w") as out:
        out.write(f"\n$ {' '.join(cmd)}\n")
        out.flush()
        try:
            return subprocess.run(cmd, cwd=cwd, stdout=out, stderr=subprocess.STDOUT, timeout=timeout).returncode
        except subprocess.TimeoutExpired:
            return None


def lake_configuration(proj, log):
    """Read declared Lake targets and output paths, translating a Lean config when needed."""
    def read(path):
        try:
            with path.open("rb") as source:
                return tomllib.load(source)
        except (OSError, ValueError):
            return {}
    if not (proj / "lakefile.lean").is_file():
        return read(proj / "lakefile.toml")
    with tempfile.TemporaryDirectory() as temp:
        translated = Path(temp) / "lakefile.toml"
        if sh(["lake", "translate-config", "toml", str(translated)], cwd=proj, timeout=90, log=log) == 0:
            return read(translated)
    # Older Lake versions may not translate. Literal library declarations are still usable.
    text = (proj / "lakefile.lean").read_text(errors="replace")
    return {"lean_lib": [{"name": name} for name in re.findall(r"(?m)^\s*lean_lib\s+([A-Za-z_][A-Za-z0-9_'.]*)", text)]}


def lake_libraries(config):
    libraries = config.get("lean_lib")
    if not isinstance(libraries, list):
        return []
    return list(dict.fromkeys(lib["name"] for lib in libraries if isinstance(lib, dict) and isinstance(lib.get("name"), str) and MODULE_RE.fullmatch(lib["name"])))


def lake_source_dirs(src, proj, config):
    """Libraries can keep their sources in a sibling directory within the checkout."""
    base = proj / str(config.get("srcDir", "."))
    candidates = [base]
    for kind in ("lean_lib", "lean_exe"):
        targets = config.get(kind)
        if isinstance(targets, list):
            candidates.extend(base / target["srcDir"] for target in targets if isinstance(target, dict) and isinstance(target.get("srcDir"), str))
    return list(dict.fromkeys(path.resolve() for path in candidates if path.is_dir() and path.resolve().is_relative_to(src.resolve()) and path.resolve() != proj.resolve()))


def lake_output(src, proj, config):
    """Clear project build products inside the checkout and return the library root."""
    build = proj / str(config.get("buildDir", ".lake/build"))
    lib = build / str(config.get("leanLibDir", "lib"))
    if any(p.is_symlink() or not p.resolve().is_relative_to(src.resolve()) for p in (build, lib)):
        return None
    # Lake's usual build directories are generated. For other layouts, clear the
    # compiler outputs only so a project with a mixed source/output directory survives.
    if build.name == "build" and build.parent.name == ".lake" and build.resolve() not in (src.resolve(), proj.resolve()):
        if build.exists():
            try:
                shutil.rmtree(build)
            except OSError:
                return None
    elif lib.is_dir():
        for path in lib.rglob("*"):
            if path.is_file() and not path.is_symlink() and path.suffix in (".olean", ".ilean", ".trace"):
                path.unlink()
    return lib


REPLAY_UNAVAILABLE = "The selected Lean toolchain does not include leanchecker. Independent replay is incomplete."


def missing_replay_tool(lines):
    return any("does not have the binary" in line and "leanchecker" in line for line in lines)


def custom_verification(proj, result, recipe, log, build_minutes, finish):
    """Run revision-reviewed commands, then independently replay their declared modules."""
    started = time.monotonic()
    verified = []
    result["custom_build"] = custom_build_summary(recipe, "incomplete", verified)
    root = proj / recipe["output_root"]
    if root.is_symlink() or not root.resolve().is_relative_to(proj.resolve()) or root.resolve() == proj.resolve():
        return finish("error", "The custom build output directory is not usable")
    shutil.rmtree(root, ignore_errors=True)
    if root.exists():
        return finish("error", "The previous custom build output could not be cleared")

    def run_step(command):
        remaining = build_minutes * 60 - (time.monotonic() - started)
        return sh(command, cwd=proj, timeout=remaining, log=log) if remaining > 0 else None

    def complete(outcome, detail, status="error"):
        result["custom_build"] = custom_build_summary(recipe, outcome, verified)
        result["build_seconds"] = int(time.monotonic() - started)
        if outcome != "passed":
            result["build_errors"] = build_error_lines(log.read_text(errors="replace"),proj)
        return finish(status, detail)

    for command in recipe["commands"]:
        helper = "@paperlane/keep-build-objects.py"
        if helper in command:
            script = Path(__file__).resolve().parents[1] / "scripts/keep-build-objects.py"
            command = [str(script) if arg == helper else arg for arg in command]
        code = run_step(command)
        if code is None:
            return complete("incomplete", "The documented custom verification ran out of time", "timeout")
        if code != 0:
            return complete("failed", "The documented custom build command did not complete successfully")
    standalone = recipe.get("standalone") is True
    if standalone or recipe.get("recompile_with_lake") is True:
        # The author checks build into temporary directories. Independently
        # rebuild each reviewed module in dependency order. For a Lake project
        # use its pinned dependencies and its configured object directory.
        if root.exists() or root.is_symlink():
            return complete("incomplete", "Module output directory was already populated")
        root.mkdir(parents=True)
        for module in recipe["modules"]:
            source = module.replace(".", "/") + ".lean"
            obj = root / source.removesuffix(".lean")
            obj.parent.mkdir(parents=True, exist_ok=True)
            prefix = ["env", "LEAN_PATH=" + str(root.resolve())] if standalone else ["lake", "env"]
            source_root = recipe.get("source_root")
            flags = ["-R", source_root] if source_root else []
            if source_root:
                source = source_root + "/" + source
            code = run_step([*prefix, "lean", "-j1", *flags, "-o", str(obj.resolve()) + ".olean", source])
            if code is None:
                return complete("incomplete", "Module compilation timed out", "timeout")
            if code != 0:
                return complete("failed", "Lean module compilation failed")
    outputs = [p for p in proj.glob(recipe["objects"]) if p.is_dir() and not p.is_symlink() and p.resolve().is_relative_to(root.resolve())]
    if len(outputs) != 1:
        return complete("incomplete", "The custom build did not produce the expected object directory")
    objects = outputs[0]
    for module in recipe["modules"]:
        path = objects / (module.replace(".", "/") + ".olean")
        if not path.is_file() or path.is_symlink() or not path.resolve().is_relative_to(objects.resolve()) or path.stat().st_size == 0:
            return complete("incomplete", "The custom build did not produce all expected compiled modules")
    try:
        command = ["lean", "--print-prefix"] if standalone else ["lake", "env", "printenv", "LEAN_PATH"]
        env = subprocess.run(command, cwd=proj, capture_output=True, text=True, timeout=60)
    except (OSError, subprocess.TimeoutExpired):
        return complete("incomplete", "The dependency environment for independent replay could not be read")
    if env.returncode or not env.stdout.strip():
        return complete("incomplete", "The dependency environment for independent replay could not be read")
    lean_path = str(objects.resolve())
    replay = []
    checker = "leanchecker"
    if standalone:
        binary = Path(env.stdout.strip()) / "bin/leanchecker"
        if not binary.is_file():
            return complete("incomplete", REPLAY_UNAVAILABLE)
        checker = str(binary)
    else:
        lean_path += os.pathsep + env.stdout.strip()
        replay = ["lake", "env"]
    flags = ["--fresh"] if recipe.get("fresh_replay") is True else []
    for module in recipe["modules"]:
        offset = log.stat().st_size
        code = run_step([*replay, "env", "LEAN_PATH=" + lean_path, checker, *flags, module])
        if code is None:
            return complete("incomplete", "The independent replay ran out of time", "timeout")
        if code != 0:
            with log.open("rb") as output:
                output.seek(offset)
                if missing_replay_tool(line.decode(errors="replace") for line in output):
                    return complete("incomplete", REPLAY_UNAVAILABLE)
            outcome = f"signal {-code}" if code < 0 else f"exit code {code}"
            return complete("failed", f"Independent replay of {module} stopped with {outcome}")
        verified.append(module)
    result["theorems"], result["axioms"], result["axiom_note"] = check_axioms(proj, log, mapped_declarations(result["paper_mappings"], proj), verified, lean_path, standalone=standalone)
    result["declarations"] = declarations_from(log)
    result["theorem_report"] = theorem_report_from(log)
    result["depends_on_sorry"] = sorry_dependency_from(log)
    text = log.read_text(errors="replace")
    result["challenge_sorries"] = challenge_sorries(proj, text)
    result["sorries"] = max(0, len(SORRY_RE.findall(text)) - result["challenge_sorries"])
    if recipe["scope"] == "partial":
        return complete("passed", "The documented short verification and independent replay passed. The full proof remains unverified.")
    if result["axiom_note"] == "no compiled modules were found":
        return complete("incomplete", "No compiled proof modules were available for the axiom inspection")
    if result.get("theorems") == 0:
        return complete("incomplete", NO_THEOREMS)
    return complete("passed", "", "sorry" if result["sorries"] or result["depends_on_sorry"] else "builds")


def run(repo, path, out, build_minutes=60, url=None, revision=None):
    """Clone `repo`, build the Lean project in `path` and write the result to `out`/result.json."""
    if not REPO_RE.match(repo) or not PATH_RE.match(path) or ".." in path.split("/"):
        raise SystemExit(f"Refusing an odd repository or path: {repo} {path}")
    if revision is not None and not COMMIT_RE.fullmatch(revision):
        raise SystemExit("A pinned revision must be a full 40-character Git commit SHA.")
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    log = out / "build.log"
    src = out / "src"
    shutil.rmtree(src, ignore_errors=True)
    result = {"repo": repo, "path": path, "commit": None, "toolchain": None, "status": "error",
              "sorries": 0, "seconds": 0, "detail": "", "minutes": build_minutes, "assumptions": [], "checked_at": iso(now()),
              "source": "pinned revision" if revision else "default branch", "requested_commit": revision}
    start = time.time()

    def finish(status, detail=""):
        result.update(status=status, detail=detail, seconds=int(time.time() - start))
        (out / "result.json").write_text(json.dumps(result, indent=1) + "\n")
        print(f"{repo}: {status} {detail}")
        return result

    if sh_retry(["git", "clone", "--depth", "1", "--quiet", url or f"https://github.com/{repo}.git", str(src)], timeout=600, log=log) != 0:
        return finish("error", "the repository could not be cloned")
    if revision:
        if sh_retry(["git", "fetch", "--depth", "1", "origin", revision], cwd=src, timeout=600, log=log) != 0:
            return finish("error", "the pinned revision could not be fetched")
        if sh(["git", "checkout", "--detach", revision], cwd=src, timeout=60, log=log) != 0:
            return finish("error", "the pinned revision could not be checked out")
    result["commit"] = subprocess.run(["git", "rev-parse", "HEAD"], cwd=src, capture_output=True, text=True).stdout.strip()
    if not COMMIT_RE.fullmatch(result["commit"]):
        result["commit"] = None
        return finish("error", "Could not identify the checked-out Git commit")
    if revision and result["commit"] != revision:
        result["commit"] = None
        return finish("error", "the pinned revision did not match the checked-out commit")
    entry = documented_project(repo, result["commit"])
    if entry.get("recursive_submodules") is True:
        # Only for reviewed source trees at an exact commit. Use recorded
        # gitlinks, never remote branch tips or custom update procedures.
        cmd = ["git", "-c", "protocol.allow=never", "-c", "protocol.https.allow=always",
               "submodule", "update", "--init", "--recursive", "--checkout", "--depth=1"]
        if sh_retry(cmd, tries=2, cwd=src, timeout=600, log=log) != 0:
            return finish("error", "The pinned Git submodules could not be fetched")
        result["recursive_submodules"] = True
    pins = entry.get("sibling_commits")
    if pins and path == entry["build_note"]["path"]:
        with tempfile.TemporaryDirectory(dir=out) as staging:
            checkout = Path(staging) / "src"
            src.rename(checkout)
            try:
                if not prepare_siblings(checkout, repo.split("/")[0], pins, log):
                    return finish("error", "Could not reproduce the sibling editions in DEPENDENCIES.json")
                result["sibling_commits"] = pins
                return build_project(checkout, path, result, log, build_minutes, finish)
            finally:
                checkout.rename(src)
    return build_project(src, path, result, log, build_minutes, finish)


def prepare_siblings(src, owner, pins, log):
    """Fetch only reviewed same-owner dependencies and match the author's edition digests."""
    try:
        editions = json.loads((src / "DEPENDENCIES.json").read_text())
        if not isinstance(editions, dict) or editions.keys() != pins.keys():
            return False
        for name, revision in pins.items():
            repo = f"{owner}/{name}"
            if not REPO_RE.fullmatch(repo) or not COMMIT_RE.fullmatch(revision):
                return False
            sibling = src.parent / name
            sibling.mkdir()
            if sh(["git", "init", "--quiet"], cwd=sibling, timeout=30, log=log) != 0:
                return False
            fetch = ["git", "fetch", "--depth=1", "--no-tags", f"https://github.com/{repo}.git", revision]
            if sh_retry(fetch, tries=2, cwd=sibling, timeout=180, log=log) != 0:
                return False
            if sh(["git", "checkout", "--detach", revision], cwd=sibling, timeout=60, log=log) != 0:
                return False
            manifest = sibling / "SHA256SUMS"
            if manifest.is_symlink() or hashlib.sha256(manifest.read_bytes()).hexdigest() != editions[name]["manifest_sha256"]:
                return False
    except (OSError, ValueError, TypeError, KeyError):
        return False
    return True


def reviewed_setup(repo, commit, path):
    """Select only reviewed commands for this exact checkout and directory."""
    entry = documented_project(repo, commit)
    if (entry.get("build_note") or {}).get("path") != path:
        return None, []
    command = {"fetch_deps": ["bash", "scripts/fetch_deps.sh"],
               "fetch_vitali": ["python3", "fetch_vitali.py"],
               "prepare_companion": ["python3", "../../prepare_dependencies.py"],
               "prepare_arrow_wilf": ["bash", str(Path(__file__).resolve().parents[1] / "scripts/prepare-arrow-wilf.sh")],
               "prepare_boolean": ["python3", "scripts/prepare_dependencies.py"],
               "lake_update": ["lake", "update"]}.get(entry.get("setup"))
    prefix = ["env", "LEAN_NUM_THREADS=1"] if entry.get("serial_build") is True else []
    return command, prefix


def recover_mathlib_tree(proj, revision, log):
    """Fetch an unadvertised Mathlib commit only when Lake failed to read that exact tree."""
    if not revision or not COMMIT_RE.fullmatch(revision):
        return False
    repo = proj / ".lake/packages/mathlib"
    if not (repo / ".git").is_dir() or not repo.resolve().is_relative_to(proj.resolve()):
        return False
    with log.open("rb") as f:
        f.seek(max(0, log.stat().st_size - 8192))
        tail = f.read().decode(errors="replace")
    if f"fatal: unable to read tree ({revision})" not in tail:
        return False
    # Do not update the manifest or fall back to a different branch.
    return sh(["git", "fetch", "--no-tags", "--depth=1",
               "https://github.com/leanprover-community/mathlib4.git", revision],
              cwd=repo, timeout=300, log=log) == 0


def build_project(src, path, result, log, build_minutes, finish):
    """Inspect and compile an already staged, isolated Lean project."""
    repo = result["repo"]
    log.touch(exist_ok=True)
    result["assumptions"] = assumption_files(src)
    result["axiom_files"] = assumption_files(src, AXIOM_FILE_RE)
    result["reports"] = report_paths(src)
    proj = src / path if path else src
    manifest_data = read_manifest(src, proj)
    result["paper_mappings"] = clean_mappings(manifest_data.get("papers")) if "papers" in manifest_data else documented_mappings(repo, result["commit"])
    result["external_inputs"] = external_inputs(src, manifest_data, result["assumptions"])
    if result["external_inputs"] is None:
        result["external_inputs"] = documented_inputs(repo, result["commit"])
    tc = proj / "lean-toolchain"
    if not tc.is_file():
        return finish("error", f"no lean-toolchain in {path or 'the root'}")
    result["toolchain"] = tc.read_text().strip()[:100]
    result["lean_files"], result["lean_lines"] = code_size(proj)
    recipe = custom_build_recipe(repo, result["commit"], path)
    standalone = recipe and recipe.get("standalone") is True
    if not standalone and not any((proj / f).is_file() for f in ("lakefile.lean", "lakefile.toml")):
        result["reason"] = "setup"
        return finish("fails", f"no lakefile in {path or 'the root'}")
    requirement = custom_build_requirement(repo, result["commit"], path)
    if requirement:
        result["custom_build_requirement"] = requirement
        return finish("error", requirement["description"])
    if not result["lean_files"] and (proj.resolve() == src.resolve() or not code_size(src)[0]):
        return finish("error", "no Lean source files in the selected Lake project")
    # Fetching Lean itself counts as setup, so a slow download is not blamed on the paper.
    if sh_retry(["elan", "toolchain", "install", result["toolchain"]], timeout=1200, log=log) != 0:
        return finish("error", "the Lean toolchain could not be installed")
    if standalone:
        return custom_verification(proj, result, recipe, log, build_minutes, finish)
    setup, prefix = reviewed_setup(repo, result["commit"], path)
    if setup and sh(setup, cwd=proj, log=log, timeout=600) != 0:
        result["reason"] = "dependencies"
        result["build_errors"] = build_error_lines(log.read_text(errors="replace"), src)
        return finish("error", "The documented dependency setup did not complete: " + " ".join(setup))
    config = lake_configuration(proj, log)
    result["lean_files"], result["lean_lines"] = code_size(proj, lake_source_dirs(src, proj, config))
    if not result["lean_files"]:
        return finish("error", "no Lean source files in the selected Lake project or its configured source directories")
    lib_root = lake_output(src, proj, config)
    if lib_root is None:
        return finish("error", "The project's build output could not be safely cleared inside the checkout")
    manifest = proj / "lake-manifest.json"
    result["mathlib"] = mathlib_rev(manifest)
    if manifest.is_file() and '"mathlib"' in manifest.read_text():
        # Downloads Mathlib's compiled files. Without them a build takes hours.
        cache = ["lake", "exe", "cache", "get"]
        code = sh(cache, cwd=proj, timeout=1800, log=log)
        if code and recover_mathlib_tree(proj, result["mathlib"], log):
            sh(cache, cwd=proj, timeout=1800, log=log)
    if recipe:
        return custom_verification(proj, result, recipe, log, build_minutes, finish)
    mark = log.stat().st_size
    began = time.time()
    targets = documented_targets(repo, result["commit"], path)
    if targets:
        result["build_targets"] = targets
    code = sh([*prefix, "lake", "build", *targets], cwd=proj, timeout=build_minutes * 60, log=log)
    if not targets and code == 0 and not project_modules(proj, lib_root):
        targets = lake_libraries(config)
        if targets:
            result["build_targets"] = targets
            remaining = build_minutes * 60 - (time.time() - began)
            code = sh([*prefix, "lake", "build", *targets], cwd=proj, timeout=remaining, log=log) if remaining > 0 else None
    result["build_seconds"] = int(time.time() - began)
    with open(log, errors="replace") as f:
        f.seek(mark)
        text = f.read()
    result["challenge_sorries"] = challenge_sorries(proj, text)
    result["sorries"] = len(SORRY_RE.findall(text)) - result["challenge_sorries"]
    if code is None:
        return finish("timeout", f"lake build ran for more than {build_minutes} minutes")
    if code != 0:
        result["reason"], result["lean_errors"] = failure_reason(text)
        result["build_errors"] = build_error_lines(text,src)
        return finish("fails", f"lake build exited with code {code}")
    modules = project_modules(proj, lib_root)
    if not modules:
        return finish("error", "lake build did not compile any project Lean modules")
    result["theorems"], result["axioms"], result["axiom_note"] = check_axioms(proj, log, mapped_declarations(result["paper_mappings"], proj), modules)
    if result["axiom_note"] == "no compiled modules were found":
        return finish("error", "The build finished but no compiled proof modules were available for inspection")
    result["declarations"] = declarations_from(log)
    result["theorem_report"] = theorem_report_from(log)
    result["depends_on_sorry"] = sorry_dependency_from(log)
    if result.get("theorems") == 0:
        return finish("error", NO_THEOREMS)
    return finish("sorry" if result["sorries"] or result["depends_on_sorry"] else "builds")


def clean(r, *, source_archive=False):
    """Keep only well-formed fields from a result written by an untrusted build job."""
    if not isinstance(r, dict) or not REPO_RE.match(str(r.get("repo", ""))) or r.get("status") not in STATUSES:
        return None
    commit = str(r.get("commit") or "")
    revision = r.get("requested_commit")
    if revision is not None and (not isinstance(revision, str) or not COMMIT_RE.fullmatch(revision)
                                 or (commit != revision and r["status"] != "error")):
        return None
    status = "sorry" if r["status"] == "builds" and r.get("depends_on_sorry") is True else r["status"]
    detail = r.get("detail") or ""
    project_path = str(r.get("path") or "")[:200] if PATH_RE.match(str(r.get("path") or "")) else ""
    custom = None
    # A reviewed recipe must have evidence for every module before a pass.
    if status in ("builds", "sorry") and not r.get("custom_build") and custom_build_recipe(r["repo"], commit, project_path):
        return None
    requirement = custom_build_requirement(r["repo"], commit, project_path)
    siblings = r.get("sibling_commits")
    if siblings is not None:
        entry = documented_project(r["repo"], commit)
        if not siblings or siblings != entry.get("sibling_commits") or project_path != entry["build_note"]["path"]:
            return None
    if r.get("custom_build") is not None:
        recipe = custom_build_recipe(r["repo"], commit, project_path)
        observed = r["custom_build"]
        if recipe is None or not isinstance(observed, dict) or not isinstance(observed.get("verified_modules"), list):
            return None
        custom = custom_build_summary(recipe, observed.get("outcome"), observed["verified_modules"])
        if status in ("builds", "sorry") and (custom["scope"] != "full" or custom["outcome"] != "passed"):
            status = "error"
            detail = "The custom verification did not establish a complete proof build"
    if requirement:
        status = "error"
        detail = requirement["description"]
    if not source_archive and status in ("builds", "sorry") and not COMMIT_RE.fullmatch(commit):
        status = "error"
        detail = "Compilation was reported but the checked-out Git commit could not be identified"
    if status in ("builds", "sorry") and r.get("theorems") == 0:
        status, detail = "error", NO_THEOREMS
    if status in ("builds", "sorry") and r.get("axiom_note") == "no compiled modules were found":
        status = "error"
        detail = "The build finished but no compiled proof modules were available for inspection"
    return {
        "repo": r["repo"],
        "path": project_path,
        "commit": commit if re.fullmatch(r"[0-9a-f]{40}", commit) else None,
        "toolchain": re.sub(r"[^\w./:+-]", "", str(r.get("toolchain") or ""))[:100] or None,
        "status": status,
        "depends_on_sorry": r.get("depends_on_sorry") if isinstance(r.get("depends_on_sorry"), bool) else None,
        "sorries": max(0, min(int(r.get("sorries") or 0), 100000)),
        "seconds": max(0, min(int(r.get("seconds") or 0), 100000)),
        "detail": requirement["description"] if requirement else re.sub(r"[^\w .,:'()-]", "", str(detail))[:200],
        "minutes": max(0, min(int(r.get("minutes") or FIRST_MINUTES), 360)),
        "assumptions": [a for a in (r.get("assumptions") or []) if isinstance(a, str) and a and PATH_RE.match(a) and ".." not in a][:MAX_ASSUMPTION_FILES],
        "axiom_files": [a for a in (r.get("axiom_files") or []) if isinstance(a, str) and a and PATH_RE.match(a) and ".." not in a][:MAX_ASSUMPTION_FILES],
        "external_inputs": clean_external_inputs(r.get("external_inputs")),
        "reports": [a for a in (r.get("reports") or []) if isinstance(a, str) and a and PATH_RE.match(a) and ".." not in a][:MAX_REPORTS],
        "reason": r["reason"] if r.get("reason") in REASONS and r["status"] == "fails" else None,
        "lean_errors": max(0, min(int(r.get("lean_errors") or 0), 100000)) if r["status"] == "fails" else 0,
        "mathlib": r["mathlib"] if isinstance(r.get("mathlib"), str) and re.fullmatch(r"[0-9a-f]{7,40}", r["mathlib"]) else None,
        "source": "pinned revision" if revision else "default branch",
        **({"recursive_submodules": True} if r.get("recursive_submodules") is True
           and documented_project(r["repo"], commit).get("recursive_submodules") is True else {}),
        "requested_commit": revision,
        **({"sibling_commits": siblings} if siblings else {}),
        "theorems": max(0, min(int(r["theorems"]), 10**7)) if isinstance(r.get("theorems"), int) else None,
        "axioms": sorted({a for a in r["axioms"] if isinstance(a, str) and AXIOM_NAME_RE.match(a) and a not in IGNORED_AXIOMS})[:MAX_AXIOMS] if isinstance(r.get("axioms"), list) else None,
        "axiom_note": re.sub(r"[^\w .,:'()-]", "", str(r.get("axiom_note") or ""))[:200],
        "declarations": clean_declarations(r.get("declarations")),
        "theorem_report": clean_theorem_report(r.get("theorem_report")),
        "paper_mappings": clean_mappings(r.get("paper_mappings")),
        "lean_files": bounded(r.get("lean_files"), 10**6),
        "lean_lines": bounded(r.get("lean_lines"), 10**8),
        "build_seconds": bounded(r.get("build_seconds"), 100000),
        **({"build_errors": ["".join(c for c in line if c.isprintable())[:300] for line in r["build_errors"][:6] if isinstance(line, str) and valid_evidence_text(line)]} if isinstance(r.get("build_errors"), list) else {}),
        **({"custom_build": custom} if custom else {}),
        **({"custom_build_requirement": requirement} if requirement else {}),
        **({"build_targets": [target for target in r["build_targets"] if isinstance(target, str) and MODULE_RE.fullmatch(target)][:100]} if isinstance(r.get("build_targets"), list) else {}),
        "challenge_sorries": bounded(r.get("challenge_sorries"), 1000) or 0,
        "checked_at": iso(now()),
    }


def bounded(v, top):
    return max(0, min(v, top)) if isinstance(v, int) and not isinstance(v, bool) else None


def clean_declarations(d):
    if not isinstance(d, dict):
        return None
    out = {k: bounded(d.get(k), 10**7) for k in DECL_KINDS}
    return out if all(v is not None for v in out.values()) else None


def snapshot(r):
    """A summary plus the complete result as observed at this check."""
    snap = {k: r.get(k) for k in HISTORY_FIELDS if k != "axiom_count"}
    snap["axiom_count"] = len(r["axioms"]) if isinstance(r.get("axioms"), list) else None
    snap["evidence"] = r.copy()
    return snap


def evidence_record(repo, r, legacy=False):
    """Canonical immutable JSON and a content-addressed path for one observation."""
    payload = {"schema": 1, "kind": "historical-summary" if legacy else "build-result",
               "repo": repo, "result": {k: v for k, v in r.items() if k not in ("evidence", "long_tried")}}
    content = json.dumps(payload, sort_keys=True, ensure_ascii=False, indent=1) + "\n"
    commit = r.get("commit") or "unavailable"
    if not re.fullmatch(r"[0-9a-f]{40}", commit):
        commit = "unavailable"
    digest = hashlib.sha256(content.encode()).hexdigest()
    return f"lean/records/{repo.lower()}/{commit}/{digest}.json", content


def history_evidence(repo, h):
    evidence = h.get("evidence")
    return evidence_record(repo, evidence) if isinstance(evidence, dict) else evidence_record(repo, h, legacy=True)


def write_records(path, records, *, history=False):
    destination = Path(path)
    create = (os.environ.get("PAPERLANE_WRITE_REPORTS") == "1"
              and destination.resolve().parent == Path("data").resolve())
    report_store.write(destination, records, create_reports=create, history=history)


def add_history(history_path, results, repos, previous=None):
    """Archive the previous latest result before replacing it, and append the new results."""
    path = Path(history_path)
    hist = load(path)
    for repo in sorted(repos):
        if repo not in results:
            continue
        entries = hist.setdefault(repo, [])
        prior = (previous or {}).get(repo)
        if prior and not any(h.get("evidence") == prior for h in entries):
            # Enrich the corresponding legacy summary without discarding its original fields.
            match = next((h for h in reversed(entries) if h.get("checked_at") == prior.get("checked_at")
                          and h.get("commit") == prior.get("commit") and "evidence" not in h), None)
            if match is not None:
                match["evidence"] = prior
            else:
                entries.append(snapshot(prior))
        entries.append(snapshot(results[repo]))
    write_records(path, hist, history=True)


def record(folder, store, run_url=None, expect=None, keep_missing=False, history=None, expected_revisions=None, expected_paths=None):
    """Merge every result.json under `folder` into the store file. Returns how many changed.

    `expect` is the set of repositories that were planned. A build job runs untrusted code,
    so a result naming any other repository is dropped.
    """
    results = load(store)
    previous = results.copy()
    n, seen = 0, set()
    for f in sorted(Path(folder).glob("**/result.json")):
        try:
            r = clean(json.loads(f.read_text()))
        except (ValueError, TypeError):
            r = None
        if (not r or (expect is not None and r["repo"] not in expect)
                or (expected_revisions is not None and r.get("requested_commit") != expected_revisions.get(r["repo"]))
                or (expected_paths is not None and r["path"] != expected_paths.get(r["repo"]))):
            print(f"Skipping a malformed or unplanned result in {f}")
            continue
        if run_url:
            r["run"] = run_url
        if keep_missing and r["status"] == "error" and results.get(r["repo"], {}).get("status") == "timeout":
            continue
        if r["status"] == "error":
            r["tries"] = previous_tries(results, r["repo"]) + 1
        results[r["repo"]] = r
        seen.add(r["repo"])
        n += 1
    # A build job that died (out of memory or disk) leaves no result. Record that, so the
    # repository is not planned again and the page keeps the plain Lean tag.
    # The longer second run keeps the first result when its own machine stopped, and marks
    # it as tried so it is not planned again.
    if keep_missing:
        for repo in (expect or set()) - seen:
            if repo in results:
                results[repo]["long_tried"] = True
    for repo in [] if keep_missing else sorted((expect or set()) - seen):
        results[repo] = {"repo": repo, "path": (expected_paths or {}).get(repo, ""), "commit": None, "toolchain": None, "status": "error", "sorries": 0,
                         "seconds": 0, "detail": MISSING_BUILD_RESULT,
                         "checked_at": iso(now()), "tries": previous_tries(results, repo) + 1,
                         **({"run": run_url} if run_url else {})}
        if (expected_revisions or {}).get(repo):
            results[repo].update(source="pinned revision", requested_commit=expected_revisions[repo])
        n += 1
    write_records(store, results)
    if history:
        add_history(history, results, seen | (set() if keep_missing else (expect or set()) - seen), previous)
    return n


MISSING_BUILD_RESULT = "Paperlane received no usable build result."


def reported_detail(result):
    """Display legacy publisher fallbacks without guessing why evidence was missing."""
    detail = result.get("detail")
    if isinstance(detail, str) and detail.lower() == "the build machine stopped before the build finished":
        return MISSING_BUILD_RESULT
    return detail


def previous_tries(results, repo):
    old = results.get(repo)
    return old.get("tries", 1) if old and old["status"] == "error" else 0


def annotate(days, results):
    """Copy each repository's build result into the papers that link it."""
    for day in days:
        for p in day["papers"]:
            for g in (p.get("signals") or {}).get("github", []):
                result = linked_result(g, results) if g.get("lean") else None
                if result:
                    g["build"] = result
                else:
                    g.pop("build", None)
    return days


def build_of(p):
    """The most useful build result among a paper's Lean repositories, or None."""
    found = [g["build"] for g in (p.get("signals") or {}).get("github", []) if g.get("build")]
    order = {s: i for i, s in enumerate(STATUSES)}
    return min(found, key=lambda b: order[b["status"]]) if found else None


def label(b, short=False):
    if b.get("custom_build_requirement"):
        return "setup required" if short else "custom setup required"
    custom = b.get("custom_build") or {}
    if custom.get("scope") == "partial" and custom.get("outcome") == "passed":
        return "partial check passed"
    if b["status"] == "builds":
        return "builds" if short else "builds, no sorry"
    if b["status"] == "sorry":
        n = b["sorries"]
        if not n and b.get("depends_on_sorry"):
            return "sorryAx" if short else "builds with a sorryAx dependency"
        return f"{n} sorry" if short else f"builds with {n} sorry warning{'s' if n != 1 else ''}"
    if b["status"] == "fails":
        if short:
            return "fails"
        why = REASONS.get(b.get("reason") or "")
        if b.get("reason") == "lean" and b.get("lean_errors"):
            n = b["lean_errors"]
            why = f"Lean reported {n} error{'s' if n != 1 else ''} in the project's own files"
        return f"does not build: {why}" if why else "does not build"
    if b["status"] == "timeout":
        return "too large" if short else "is too large to build within the check's time limit"
    return "unchecked" if short else "could not be checked"
