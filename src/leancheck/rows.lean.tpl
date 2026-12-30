  -- Report each selected theorem separately.
  let sorted := authored.qsort (fun a b => a.toString < b.toString)
  let preferred : Array String := #[@NAMES@]
  let ordered := sorted.filter (fun n => preferred.contains n.toString) ++ sorted.filter (fun n => !preferred.contains n.toString)
  IO.println "PAPERLANE_THEOREM_SELECTION @SELECTION@"
  IO.println s!"PAPERLANE_THEOREM_TOTAL {ordered.size}"
  for n in ordered.extract 0 @LIMIT@ do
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
      IO.println s!"PAPERLANE_THEOREM_ROW {row.compress}"
    catch _ =>
      -- One unprintable statement must not discard the dependency summary.
      IO.println "PAPERLANE_ROW_UNAVAILABLE"
  IO.println "PAPERLANE_THEOREM_DONE"
