<p align="center">
  <img src="docs/banner.svg" alt="Paperlane: read the day's mathematics in a minute." width="100%">
</p>

<p align="center">
  <a href="https://pragyaangaur.dev/paperlane/"><img alt="Live site" src="https://img.shields.io/badge/live-pragyaangaur.dev%2FPaperlane-c8f53c?style=flat-square&labelColor=111210"></a>
  <a href="https://github.com/pragyaangaur/paperlane/actions/workflows/daily.yml"><img alt="Daily issue" src="https://img.shields.io/github/actions/workflow/status/pragyaangaur/paperlane/daily.yml?style=flat-square&label=daily%20issue&labelColor=111210"></a>
  <img alt="Updated every weekday at 06:28 UTC" src="https://img.shields.io/badge/updated-weekdays%2006%3A28%20UTC-eceee8?style=flat-square&labelColor=111210">
  <img alt="No cookies" src="https://img.shields.io/badge/cookies-none-eceee8?style=flat-square&labelColor=111210">
</p>

<p align="center">
  <a href="https://pragyaangaur.dev/paperlane/"><b>Read today's issue</b></a>
  &nbsp;·&nbsp;
  <a href="https://pragyaangaur.dev/paperlane/ask.html">Ask your AI</a>
  &nbsp;·&nbsp;
  <a href="https://pragyaangaur.dev/paperlane/email.html">Get it by email</a>
  &nbsp;·&nbsp;
  <a href="https://pragyaangaur.dev/paperlane/lean.html">Lean builds</a>
  &nbsp;·&nbsp;
  <a href="https://pragyaangaur.dev/paperlane/llms.txt">llms.txt</a>
  &nbsp;·&nbsp;
  <a href="https://pragyaangaur.dev/paperlane/about.html">About</a>
</p>

Every weekday a few hundred new mathematics papers come out. One night of them is about 57,000 words of abstracts, the length of a short novel, and almost nobody sees it happen. Paperlane turns each night into one short issue that you can skim in a minute and your AI assistant can read in seconds.

Type anything you are curious about and the matching papers from last night appear as you type. If you do research, type what you work on and the closest papers come first. If you would rather not read papers at all, paste one prompt into the AI you already pay for, and it tells you what mathematicians found last night in plain words. Paperlane is free and needs no account.

<p align="center">
  <img src="docs/home.png" alt="The Paperlane home page, where typing prime numbers shows the matching papers from last night" width="92%">
</p>

## Start in ten seconds

1. Open [Paperlane](https://pragyaangaur.dev/paperlane/).
2. Type a topic, such as `random walks`, or press one of the suggestions under the box.
3. Open any paper that catches your eye, or press **see all** to get the whole issue ranked for what you typed.

<p align="center">
  <img src="docs/search.png" alt="The day's issue searched for random walks, best match first, with the matching words highlighted under each paper" width="92%">
</p>

## What you can do

- **Search the night.** One box ranks every paper against what you type, best match first, and shows the words that matched. It uses BM25, the formula behind most search engines, and counts words in a title twice. British and American spellings match each other. The search runs in your browser, so nothing you type is sent anywhere, and Paperlane never ranks a paper by who wrote it.
- **Skim by field.** With no search, papers sit under their main field, three at a time until you ask for the rest. Fields you pick move to the top next time.
- **Keep code and proofs.** The **Code** and **Lean** buttons keep only papers that link to code or to a Lean formalisation.
- **Open any paper.** Paste an arXiv link or id into the box in the header. Papers from any issue open on their own page, and older papers are looked up for you.
- **Take the Markdown.** Every paper has a Markdown version one click away, ready for a chat window or your notes.
- **Keep your own digest.** [My digest](https://pragyaangaur.dev/paperlane/mine.html) shows only the papers in your fields, by the authors you follow or on your topics. Your choices stay in your browser or in a link you can bookmark.
- **Share a find.** Every paper, issue and Lean result has a share button, which opens your phone's share sheet or copies the link.
- **Get it by email.** A short email each weekday morning gives the night's numbers, the papers whose Lean proofs compile and the busiest fields, with links into the issue. [Sign up here](https://pragyaangaur.dev/paperlane/email.html).

## If you are not a mathematician

Paste this into ChatGPT, Claude, Gemini or any assistant that can open web pages:

> Read https://pragyaangaur.dev/paperlane/latest-titles.md, the list of new maths papers from the latest Paperlane issue. Pick the two results a curious person with no maths degree would find most surprising, read their abstracts in https://pragyaangaur.dev/paperlane/latest.md, and explain each one in plain words with an everyday example.

## Get a briefing every morning

Many assistants can now run scheduled routines. Open [ask AI in routine mode](https://pragyaangaur.dev/paperlane/ask.html?mode=routine), pick a time and your timezone, type what you work on, and Paperlane writes a prompt that sets up a routine for every weekday. Each run reads the new issue and sends you the three papers worth your time. On days with no new issue it says so in one line. The page shows when the new issue arrives in your own timezone, so you can pick a time after it.

## What Paperlane does for your AI

- **A night of maths is a short novel.** Paperlane reads it once and hands your assistant an index of about 7,500 words, so the answer is fast and cheap.
- **Some answers need real work.** Checking every linked repository for a Lean project takes real requests, and compiling the proofs takes real computing time. Paperlane does this once, for everyone.
- **Nothing is made up.** Every tag is a plain check that anyone can repeat, so an assistant reading Paperlane cannot be fooled into claiming a proof that does not exist.
- **It remembers.** Every issue stays in the archive, so you can look back across weeks and see when a paper was revised.

## For your AI agent

Open [**ask AI**](https://pragyaangaur.dev/paperlane/ask.html) to build a prompt and copy it, or write your own:

> Read https://pragyaangaur.dev/paperlane/latest-titles.md, Paperlane's index of today's new maths papers. My interests are extremal graph theory and polyominoes. Pick the candidates that fit, read their abstracts in https://pragyaangaur.dev/paperlane/latest.md, and tell me which three papers I should read and why.

Tools can fetch the same files directly:

```bash
curl -s https://pragyaangaur.dev/paperlane/latest-titles.md | head
```

| File | What it holds |
| --- | --- |
| [`llms.txt`](https://pragyaangaur.dev/paperlane/llms.txt) | A guide to every file below, written for language models |
| [`latest-titles.md`](https://pragyaangaur.dev/paperlane/latest-titles.md) | One line per paper with its id, fields, tags, title and authors |
| [`latest.md`](https://pragyaangaur.dev/paperlane/latest.md) | The whole issue with abstracts |
| [`latest.json`](https://pragyaangaur.dev/paperlane/latest.json) | The whole issue with every field |
| `latest/<field>.md` | One field of the issue, for example [`latest/math.CO.md`](https://pragyaangaur.dev/paperlane/latest/math.CO.md) |
| `p/<arXiv id>.md` | One paper, for example [`p/2610.30655.md`](https://pragyaangaur.dev/paperlane/p/2610.30655.md) |
| [`feed.xml`](https://pragyaangaur.dev/paperlane/feed.xml) | RSS for your feed reader |
| `feed/<field>.xml` | RSS for one field, for example [`feed/math.CO.xml`](https://pragyaangaur.dev/paperlane/feed/math.CO.xml) |
| [`lean/papers.json`](https://pragyaangaur.dev/paperlane/lean/papers.json) | Every Lean build result keyed by arXiv id, with links to the paper and the code and the code's licence |
| [`lean/feed.xml`](https://pragyaangaur.dev/paperlane/lean/feed.xml) | RSS of the newest Lean build results |
| [`hexagon.json`](https://pragyaangaur.dev/paperlane/hexagon.json) | Recent Hexagon work metadata and linked code signals |
| [`lean/hexagon-papers.json`](https://pragyaangaur.dev/paperlane/lean/hexagon-papers.json) | Lean results keyed by Hexagon identifier |

## How it works

<p align="center">
  <img src="docs/how-it-works.svg" alt="Every night arXiv announces new papers, a daily job at 06:28 UTC collects them, checks code and Lean projects, and publishes the issue for you and your AI agent" width="100%">
</p>

A scheduled job collects the night's announcement and looks up the details of each paper. It checks every linked GitHub repository for a Lean project and then publishes the issue in every format at once. Every tag comes from a simple check that anyone can repeat, and no language model decides anything about a paper.

## Lean builds

Every Lean project linked from a paper is cloned and built on a clean machine. Paperlane installs the Lean version named in `lean-toolchain`, downloads Mathlib's cache when the project uses Mathlib, runs `lake build` and counts the `declaration uses sorry` warnings. The build runs with no secrets and no write access, because it runs the authors' code. A passing build shows that the project compiles at that commit. It does not show that the Lean statements match the theorems in the paper.

[Lean builds](https://pragyaangaur.dev/paperlane/lean.html) lists every checked project. Each one has a page with the commit, the Lean version, the code's licence and the papers that link it. The Lean code belongs to the paper's authors, so Paperlane shows the licence GitHub detects on each repository and never relicenses the code.

All results are in [`lean/papers.json`](https://pragyaangaur.dev/paperlane/lean/papers.json), one entry per arXiv paper with links to the paper and each project, the build result and the code's licence. [Prove2Me](https://prove2.me) imports this file automatically. [Hexagon works](https://pragyaangaur.dev/paperlane/hexagon.html) has its own searchable index, Lean JSON and RSS feed. Hexagon identifiers have a separate namespace and repositories linked by both sources share build records. See [Hexagon ingestion](docs/hexagon.md). Individual theorem statements and axiom dependencies, immutable build records, and [author-supplied paper-to-Lean mappings](docs/lean-records.md) are available on project pages.

<p align="center">
  <img src="docs/lean.png" alt="The Lean builds page, listing every checked Lean project with a badge that says whether it builds" width="92%">
</p>

### A badge for your README

If your paper links a Lean project, its page on Paperlane has a badge that shows the newest result and links back to that page. Copy the Markdown from the page, or build it from your repository's name:

```markdown
[![Paperlane Lean](https://pragyaangaur.dev/paperlane/lean/OWNER/REPO.svg)](https://pragyaangaur.dev/paperlane/lean/OWNER/REPO.html)
```

The same result is available as shields.io endpoint JSON at `lean/OWNER/REPO.json`, and `lean/arxiv/<arXiv id>.svg` gives one badge per paper.

## What the tags mean

| Tag | Meaning |
| --- | --- |
| `∎ lean` | A linked GitHub repository contains a Lean project (`lean-toolchain` or a `lakefile`), not built yet |
| `∎ lean builds` | The Lean project built on a clean machine with no `sorry` |
| `∎ lean 3 sorry` | The Lean project built, but Lean reported proofs left as `sorry` |
| `∎ lean fails` | The Lean project did not build, or ran past the time limit |
| `□ lean` | The paper says it is formalised in Lean, but no repository was found |
| `code` | The abstract or comments link to code on GitHub, GitLab or a similar host |
| `via cs.CC` | A paper from another subject that its authors also listed under mathematics |
| `v2` | A revised version of an older paper |

<table>
  <tr>
    <td width="70%"><img src="docs/paper.png" alt="A single paper page set like the first page of a LaTeX preprint, with its Lean project highlighted"></td>
    <td width="30%"><img src="docs/phone.png" alt="Paperlane on a phone"></td>
  </tr>
</table>

## Written about Paperlane

- The [Proofs and Prompts newsfeed](https://proofsandprompts.com/newsfeed/) reported the Lean build check on 16 November 2026.
- Papex wrote a guide, [How to check a Lean proof that comes with a paper](https://papex.org/blog/how-to-check-a-lean-proof-from-a-paper), on 17 November 2026. It explains what Paperlane's builds show and what they leave open.

## Privacy

Paperlane counts visits with [GoatCounter](https://www.goatcounter.com), which sets no cookies and stores no personal data. It also counts a few anonymous events, such as a prompt being copied, to learn which features people use. Your fields and interests stay in your browser. If you sign up for the email, your address is kept by Kit, which sends it, and Paperlane never shares it.

## What comes next

- An email that can be limited to the fields you follow.
- A direct connection for AI assistants, so an agent can ask Paperlane for today's papers in your fields.

## Feedback

Paperlane is new and changes quickly. If something feels wrong or you want a feature, please [open an issue](https://github.com/pragyaangaur/paperlane/issues).

Paper details come from arXiv. Thank you to arXiv for use of its open access interoperability.

## License

Paperlane's code is open source under the [Apache License 2.0](LICENSE). You may use, copy, change and share it for any purpose, including commercial use, as long as copies keep the license and its notices. The name Paperlane is not part of the license, so a copy that you run yourself should go by a different name.

The data that Paperlane produces itself, such as the signals, the Lean build results in `data/lean.json` and `lean/papers.json`, and the daily JSON and Markdown files, is free to reuse under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) with a link back to Paperlane.

These licenses cover only Paperlane's own code, design and data. Paper titles, abstracts and other paper details belong to their authors and come from arXiv under arXiv's own terms. The Geist fonts are under the SIL Open Font License and Latin Modern is under the GUST Font License.
