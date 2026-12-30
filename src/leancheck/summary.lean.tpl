import Lean
@IMPORTS@
set_option maxRecDepth 4096 in
open Lean Elab Command in
#eval show CommandElabM Unit from do
  let env ← getEnv
  let mine : NameSet := (@MODULES@).foldl (fun s n => s.insert n) {}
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
  let mut seen : NameSet := {}
  let mut axs : NameSet := {}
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
  IO.println s!"PAPERLANE_THEOREMS {thms}"
  IO.println s!"PAPERLANE_DECLS {dThm} {dDef} {dType} {dAx}"
  for a in axs.toList do
    IO.println s!"PAPERLANE_AXIOM {a}"
