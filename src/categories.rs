//! arXiv mathematics subject classes, including aliases.
use serde_json::Value;
pub fn name(cat: &str) -> &str {
    match cat {
        "math.AC" => "Commutative Algebra",
        "math.AG" => "Algebraic Geometry",
        "math.AP" => "Analysis of PDEs",
        "math.AT" => "Algebraic Topology",
        "math.CA" => "Classical Analysis and ODEs",
        "math.CO" => "Combinatorics",
        "math.CT" => "Category Theory",
        "math.CV" => "Complex Variables",
        "math.DG" => "Differential Geometry",
        "math.DS" => "Dynamical Systems",
        "math.FA" => "Functional Analysis",
        "math.GM" => "General Mathematics",
        "math.GN" => "General Topology",
        "math.GR" => "Group Theory",
        "math.GT" => "Geometric Topology",
        "math.HO" => "History and Overview",
        "math.IT" => "Information Theory",
        "math.KT" => "K-Theory and Homology",
        "math.LO" => "Logic",
        "math.MG" => "Metric Geometry",
        "math.MP" => "Mathematical Physics",
        "math.NA" => "Numerical Analysis",
        "math.NT" => "Number Theory",
        "math.OA" => "Operator Algebras",
        "math.OC" => "Optimization and Control",
        "math.PR" => "Probability",
        "math.QA" => "Quantum Algebra",
        "math.RA" => "Rings and Algebras",
        "math.RT" => "Representation Theory",
        "math.SG" => "Symplectic Geometry",
        "math.SP" => "Spectral Theory",
        "math.ST" => "Statistics Theory",
        cat => cat,
    }
}
pub fn math_categories(cats: &Value) -> Vec<String> {
    let mut out = vec![];
    for cat in cats
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let cat = match cat {
            "math-ph" => "math.MP",
            "cs.IT" => "math.IT",
            "stat.TH" => "math.ST",
            c => c,
        };
        if name(cat) != cat && !out.iter().any(|c| c == cat) {
            out.push(cat.to_owned());
        }
    }
    out
}
