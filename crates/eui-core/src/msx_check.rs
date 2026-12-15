//! Checks an EPANET-MSX input file against its network before it runs: what
//! EPANET-MSX would refuse (by the rules of its input reader), and what it
//! accepts but is probably not meant.

use crate::msx::MsxFile;
use crate::network::{Network, NodeKind};

/// A problem of an MSX file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MsxIssue {
    /// The section to correct, e.g. `PIPES` (see [`crate::msx::SECTIONS`]).
    pub section: &'static str,
    /// EPANET-MSX does not run with it; otherwise it only needs a look.
    pub error: bool,
    /// The message, with a `{}` for each of `values`.
    pub text: &'static str,
    pub values: Vec<String>,
}

const NO_NODE: &str = "The network has no node “{}”.";
const NO_LINK: &str = "The network has no link “{}”.";

impl MsxIssue {
    /// Whether the file names a node or link that its network does not have.
    pub fn not_in_network(&self) -> bool {
        self.text == NO_NODE || self.text == NO_LINK
    }
}

/// Reports all nodes (or links) where `[REPORT]` lists any that are not in
/// the network.
pub fn report_all(file: &mut MsxFile, net: &Network) {
    let Some(s) = crate::msx::SECTIONS.iter().find(|s| s.name == "REPORT") else {
        return;
    };
    let mut rows = file.rows(s);
    for r in &mut rows {
        let (nodes, links) = (keyword(&["NODE"], &r[0]), keyword(&["LINK"], &r[0]));
        let mut ids = r[1].split_whitespace();
        let first = r[1].split_whitespace().next().unwrap_or_default();
        if !one_of(&["ALL", "NONE"], first)
            && ids.any(|id| {
                nodes && net.node_index(id).is_none() || links && net.link_index(id).is_none()
            })
        {
            // its comment was about the IDs
            (r[1], r[2]) = ("ALL".into(), String::new());
        }
    }
    file.set_rows(s, &rows);
}

/// The hydraulic variables of expressions, in any case.
const VARIABLES: [&str; 9] = ["D", "Q", "U", "Re", "Us", "Ff", "Av", "Kc", "Len"];

const FUNCTIONS: [&str; 19] = [
    "COS", "SIN", "TAN", "COT", "ABS", "SGN", "SQRT", "LOG", "EXP", "ASIN", "ACOS", "ATAN", "ACOT",
    "SINH", "COSH", "TANH", "COTH", "LOG10", "STEP",
];

fn one_of(list: &[&str], id: &str) -> bool {
    list.iter().any(|v| v.eq_ignore_ascii_case(id))
}

/// Whether a keyword starts with one of `words`, as EPANET-MSX matches them.
fn keyword(words: &[&str], token: &str) -> bool {
    words.iter().any(|w| {
        token
            .get(..w.len())
            .is_some_and(|t| t.eq_ignore_ascii_case(w))
    })
}

fn number(token: &str) -> Option<f64> {
    token.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// The names in an expression, and whether it is well formed.
fn expression(text: &str) -> (Vec<String>, bool) {
    let c: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    let digit = |k: usize| c.get(k).is_some_and(char::is_ascii_digit);
    let mut names = Vec::new();
    let (mut depth, mut k) = (0, 0);
    // a number, a name or a parenthesis comes next, rather than an operator
    let mut operand = true;
    // a sign may stand at the start and after a parenthesis
    let mut start = true;
    while k < c.len() {
        let first = std::mem::take(&mut start);
        match c[k] {
            '(' if operand => {
                depth += 1;
                start = true;
            }
            ')' if !operand && depth > 0 => depth -= 1,
            '+' | '-' if operand && (first || (c[k] == '-' && digit(k + 1))) => {}
            '+' | '-' | '*' | '/' | '^' if !operand => operand = true,
            x if operand && (x.is_ascii_digit() || x == '.') => {
                while digit(k) || c.get(k) == Some(&'.') {
                    k += 1;
                }
                if matches!(c.get(k), Some('e' | 'E')) {
                    k += 1;
                    if matches!(c.get(k), Some('+' | '-')) {
                        k += 1;
                    }
                    if !digit(k) {
                        return (names, false);
                    }
                    while digit(k) {
                        k += 1;
                    }
                }
                operand = false;
                continue;
            }
            x if operand && (x.is_ascii_alphabetic() || x == '_') => {
                let from = k;
                while c
                    .get(k)
                    .is_some_and(|x| x.is_ascii_alphanumeric() || *x == '_')
                {
                    k += 1;
                }
                let name: String = c[from..k].iter().collect();
                if one_of(&FUNCTIONS, &name) {
                    if c.get(k) != Some(&'(') {
                        return (names, false);
                    }
                } else {
                    names.push(name);
                    operand = false;
                }
                continue;
            }
            _ => return (names, false),
        }
        k += 1;
    }
    (names, depth == 0 && !operand)
}

/// The problems of `file` in `net`, those that stop EPANET-MSX first.
pub fn check(file: &MsxFile, net: &Network) -> Vec<MsxIssue> {
    let mut out: Vec<MsxIssue> = Vec::new();
    let mut add = |section, error, text, values: &[&str]| {
        let issue = MsxIssue {
            section,
            error,
            text,
            values: values.iter().map(|v| v.to_string()).collect(),
        };
        if !out.contains(&issue) {
            out.push(issue);
        }
    };
    let model = file.model();
    let species = |id: &str| model.species.iter().find(|s| s.id == id);
    let terms: Vec<Vec<String>> = file.entries("TERMS");

    if model.species.is_empty() {
        add("SPECIES", true, "The model has no species.", &[]);
    }

    // names are unique over species, coefficients and terms
    let mut names: Vec<&str> = Vec::new();
    let all = (model.species.iter().map(|s| ("SPECIES", s.id.as_str())))
        .chain(
            model
                .coefficients
                .iter()
                .map(|c| ("COEFFICIENTS", c.id.as_str())),
        )
        .chain(terms.iter().map(|t| ("TERMS", t[0].as_str())));
    for (section, id) in all {
        if one_of(&VARIABLES, id) {
            add(
                section,
                true,
                "“{}” is a name EPANET-MSX keeps for itself.",
                &[id],
            );
        } else if names.contains(&id) {
            add(section, true, "The name “{}” is used twice.", &[id]);
        }
        names.push(id);
    }

    for t in file.entries("OPTIONS") {
        let Some(value) = t.get(1) else { continue };
        let name = t[0].to_ascii_uppercase();
        let positive = |least: f64| number(value).is_some_and(|v| v >= least);
        let ok = match name.as_str() {
            "AREA_UNITS" => keyword(&["FT2", "M2", "CM2"], value),
            "RATE_UNITS" => keyword(&["SEC", "MIN", "HR", "DAY"], value),
            "SOLVER" => keyword(&["EUL", "RK5", "ROS2"], value),
            "COUPLING" => keyword(&["NONE", "FULL"], value),
            "TIMESTEP" => positive(0.001),
            "ATOL" | "RTOL" => number(value).is_some(),
            "SEGMENTS" => positive(1.0),
            "PECLET" => positive(f64::MIN_POSITIVE),
            "COMPILER" => true,
            _ => {
                add("OPTIONS", true, "There is no option “{}”.", &[&t[0]]);
                continue;
            }
        };
        if !ok {
            add(
                "OPTIONS",
                true,
                "Option {} cannot be “{}”.",
                &[&name, value],
            );
        }
    }

    for t in file.entries("SPECIES") {
        if t.len() < 3 {
            add(
                "SPECIES",
                true,
                "The row “{}” is not complete.",
                &[&t.join(" ")],
            );
        } else if !keyword(&["BULK", "WALL"], &t[0]) {
            add("SPECIES", true, "“{}” is not a type to use here.", &[&t[0]]);
        }
        for v in t.iter().skip(3).take(2).filter(|v| number(v).is_none()) {
            add("SPECIES", true, "“{}” is not a number.", &[v]);
        }
    }

    for t in file.entries("COEFFICIENTS") {
        if !keyword(&["CONST", "PARAM"], &t[0]) {
            add(
                "COEFFICIENTS",
                true,
                "“{}” is not a type to use here.",
                &[&t[0]],
            );
        } else if t.len() < 2 {
            add(
                "COEFFICIENTS",
                true,
                "The row “{}” is not complete.",
                &[&t[0]],
            );
        } else if t.len() < 3 {
            add(
                "COEFFICIENTS",
                false,
                "Coefficient “{}” has no value: it is 0.",
                &[&t[1]],
            );
        } else if number(&t[2]).is_none() {
            add("COEFFICIENTS", true, "“{}” is not a number.", &[&t[2]]);
        }
    }

    // the names an expression uses must exist (in the same case)
    let mut formula = |section: &'static str, id: &str, text: &str| -> Vec<String> {
        let (used, well_formed) = expression(text);
        if !well_formed {
            add(
                section,
                true,
                "The expression of “{}” is not correct.",
                &[id],
            );
        }
        for name in &used {
            if !names.contains(&name.as_str()) && !one_of(&VARIABLES, name) {
                add(
                    section,
                    true,
                    "The expression of “{}” uses “{}”, which is not defined.",
                    &[id, name],
                );
            }
        }
        used
    };
    let mut uses: Vec<(&str, Vec<String>)> = Vec::new();
    for t in &terms {
        uses.push((&t[0], formula("TERMS", &t[0], &t[1..].concat())));
    }
    let mut reactions = Vec::new();
    for section in ["PIPES", "TANKS"] {
        for t in file.entries(section) {
            if t.len() >= 3 {
                formula(section, &t[1], &t[2..].concat());
            }
            reactions.push((section, t));
        }
    }

    // terms that only use each other never get a value
    loop {
        let names: Vec<&str> = uses.iter().map(|u| u.0).collect();
        let before = uses.len();
        uses.retain(|(_, used)| used.iter().any(|n| names.contains(&n.as_str())));
        if uses.len() == before {
            break;
        }
    }
    if let Some((id, _)) = uses.first() {
        add("TERMS", true, "Term “{}” depends on itself.", &[id]);
    }

    let mut done: Vec<(&str, &str)> = Vec::new();
    for (section, t) in &reactions {
        if !keyword(&["RATE", "EQUIL", "FORMULA"], &t[0]) {
            add(section, true, "“{}” is not a type to use here.", &[&t[0]]);
        } else if t.len() < 3 {
            add(
                section,
                true,
                "The row “{}” is not complete.",
                &[&t.join(" ")],
            );
        }
        let Some(id) = t.get(1) else { continue };
        if species(id).is_none() {
            add(section, true, "There is no species “{}”.", &[id]);
        } else if done.contains(&(*section, id)) {
            add(section, true, "Species “{}” has two expressions.", &[id]);
        }
        done.push((section, id));
    }
    // the species without a reaction, in one note
    let without = |section: &str, walls: bool| -> String {
        let ids: Vec<&str> = (model.species.iter())
            .filter(|s| (walls || !s.wall) && !done.contains(&(section, s.id.as_str())))
            .map(|s| s.id.as_str())
            .collect();
        ids.join(", ")
    };
    let ids = without("PIPES", true);
    if !ids.is_empty() {
        add("PIPES", false, "No reaction in pipes: {}", &[&ids]);
    }
    let ids = without("TANKS", false);
    if !ids.is_empty() && net.nodes.iter().any(|n| n.kind == NodeKind::Tank) {
        add("TANKS", false, "No reaction in tanks: {}", &[&ids]);
    }

    let mut given: Vec<String> = Vec::new();
    for t in file.entries("QUALITY") {
        // GLOBAL has no node or link
        let global = keyword(&["GLOBAL"], &t[0]);
        if !global && !keyword(&["NODE", "LINK"], &t[0]) {
            add("QUALITY", true, "“{}” is not a type to use here.", &[&t[0]]);
            continue;
        }
        let at = if global { 1 } else { 2 };
        let (Some(id), Some(value)) = (t.get(at), t.get(at + 1)) else {
            add(
                "QUALITY",
                true,
                "The row “{}” is not complete.",
                &[&t.join(" ")],
            );
            continue;
        };
        if keyword(&["NODE"], &t[0]) && net.node_index(&t[1]).is_none() {
            add("QUALITY", true, NO_NODE, &[&t[1]]);
        }
        if keyword(&["LINK"], &t[0]) && net.link_index(&t[1]).is_none() {
            add("QUALITY", true, NO_LINK, &[&t[1]]);
        }
        if species(id).is_none() {
            add("QUALITY", true, "There is no species “{}”.", &[id]);
        }
        if number(value).is_none() {
            add("QUALITY", true, "“{}” is not a number.", &[value]);
        }
        given.push(id.clone());
    }

    for t in file.entries("SOURCES") {
        if !keyword(&["CONC", "MASS", "SETPOINT", "FLOW"], &t[0]) {
            add("SOURCES", true, "“{}” is not a type to use here.", &[&t[0]]);
        }
        if t.len() < 4 {
            add(
                "SOURCES",
                true,
                "The row “{}” is not complete.",
                &[&t.join(" ")],
            );
            continue;
        }
        if net.node_index(&t[1]).is_none() {
            add("SOURCES", true, NO_NODE, &[&t[1]]);
        }
        match species(&t[2]) {
            None => add("SOURCES", true, "There is no species “{}”.", &[&t[2]]),
            Some(s) if s.wall => add(
                "SOURCES",
                false,
                "“{}” is on pipe walls: its source is ignored.",
                &[&t[2]],
            ),
            _ => given.push(t[2].clone()),
        }
        if number(&t[3]).is_none() {
            add("SOURCES", true, "“{}” is not a number.", &[&t[3]]);
        }
        if let Some(p) = t.get(4)
            && !model.patterns.contains(p)
        {
            add("SOURCES", true, "The model has no pattern “{}”.", &[p]);
        }
    }
    // a species with a rate starts from a value; the others are computed
    let start: Vec<&str> = (reactions.iter())
        .filter(|(section, t)| *section == "PIPES" && keyword(&["RATE"], &t[0]))
        .filter_map(|(_, t)| t.get(1))
        .filter(|id| species(id).is_some() && !given.contains(id))
        .map(String::as_str)
        .collect();
    if !start.is_empty() {
        let ids = start.join(", ");
        add(
            "QUALITY",
            false,
            "No initial value, starting from 0: {}",
            &[&ids],
        );
    }

    for t in file.entries("PARAMETERS") {
        if t.len() < 4 {
            add(
                "PARAMETERS",
                false,
                "The row “{}” is not complete.",
                &[&t.join(" ")],
            );
            continue;
        }
        if keyword(&["PIPE"], &t[0]) {
            if net.link_index(&t[1]).is_none() {
                add("PARAMETERS", true, NO_LINK, &[&t[1]]);
            }
        } else if !keyword(&["TANK"], &t[0]) {
            add(
                "PARAMETERS",
                true,
                "“{}” is not a type to use here.",
                &[&t[0]],
            );
        } else if net.node_index(&t[1]).is_none() {
            add("PARAMETERS", true, NO_NODE, &[&t[1]]);
        }
        if !model.parameters().any(|p| p.id == t[2]) {
            add(
                "PARAMETERS",
                true,
                "There is no PARAMETER “{}” in Coefficients.",
                &[&t[2]],
            );
        }
        if number(&t[3]).is_none() {
            add("PARAMETERS", true, "“{}” is not a number.", &[&t[3]]);
        }
    }

    for t in file.entries("PATTERNS") {
        if t.len() < 2 {
            add("PATTERNS", true, "The row “{}” is not complete.", &[&t[0]]);
        }
        for v in t.iter().skip(1).filter(|v| number(v).is_none()) {
            add("PATTERNS", true, "“{}” is not a number.", &[v]);
        }
    }

    for t in file.entries("DIFFUSIVITY") {
        if species(&t[0]).is_none() {
            add("DIFFUSIVITY", true, "There is no species “{}”.", &[&t[0]]);
        }
        match t.get(1) {
            None => add(
                "DIFFUSIVITY",
                true,
                "The row “{}” is not complete.",
                &[&t[0]],
            ),
            Some(v) if number(v).is_none_or(|v| v < 0.0) => {
                add("DIFFUSIVITY", true, "“{}” is not a number.", &[v]);
            }
            _ => {}
        }
    }

    for t in file.entries("REPORT") {
        if t.len() < 2 || one_of(&["ALL", "NONE"], &t[1]) {
            continue;
        }
        if keyword(&["NODE"], &t[0]) {
            for id in t[1..].iter().filter(|id| net.node_index(id).is_none()) {
                add("REPORT", true, NO_NODE, &[id]);
            }
        } else if keyword(&["LINK"], &t[0]) {
            for id in t[1..].iter().filter(|id| net.link_index(id).is_none()) {
                add("REPORT", true, NO_LINK, &[id]);
            }
        } else if keyword(&["SPECIE"], &t[0]) && species(&t[1]).is_none() {
            add("REPORT", true, "There is no species “{}”.", &[&t[1]]);
        }
    }

    out.sort_by_key(|i| !i.error);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::msx::examples;

    fn example() -> Network {
        Network::from_inp(examples::INP).expect("the example network")
    }

    fn texts(msx: &str) -> Vec<(&'static str, bool, String)> {
        check(&MsxFile::new("a.msx", msx), &example())
            .iter()
            .map(|i| {
                let text = i
                    .values
                    .iter()
                    .fold(i.text.to_string(), |t, v| t.replacen("{}", v, 1));
                (i.section, i.error, text)
            })
            .collect()
    }

    #[test]
    fn the_example_has_no_errors() {
        let note = "No initial value, starting from 0: AS5".to_string();
        assert_eq!(texts(examples::MSX), [("QUALITY", false, note)]);
    }

    #[test]
    fn expressions_are_read_as_by_the_engine() {
        for ok in ["-Kb*CL2", "1.5e-3*(a+b)^2", "a*-2", "EXP(-k/(T+1))", "(a)"] {
            assert!(expression(ok).1, "{ok}");
        }
        for bad in ["", "a*", "(a", "a)", "a*-b", "2a", "LOG*a", "a,b", "1e"] {
            assert!(!expression(bad).1, "{bad}");
        }
        assert_eq!(expression("-K_1*abs(Q) + 2e3").0, ["K_1", "Q"]);
    }

    #[test]
    fn problems_lead_to_their_section() {
        let all = texts(
            "[SPECIES]\n BULK X MG\n BULK Y MG\n[COEFFICIENTS]\n CONSTANT k 1,5\n CONSTANT Q 1\n\
             [TERMS]\n a b+1\n b a\n[PIPES]\n RATE X -k*x\n RATE Z 1\n\
             [QUALITY]\n NODE none X 1\n[SOURCES]\n MASS A X 1 pat\n[PARAMETERS]\n PIPE 1 k 2\n",
        );
        for (section, error, text) in [
            ("COEFFICIENTS", true, "“1,5” is not a number."),
            (
                "COEFFICIENTS",
                true,
                "“Q” is a name EPANET-MSX keeps for itself.",
            ),
            ("TERMS", true, "Term “a” depends on itself."),
            (
                "PIPES",
                true,
                "The expression of “X” uses “x”, which is not defined.",
            ),
            ("PIPES", true, "There is no species “Z”."),
            ("PIPES", false, "No reaction in pipes: Y"),
            ("QUALITY", true, "The network has no node “none”."),
            ("SOURCES", true, "The model has no pattern “pat”."),
            (
                "PARAMETERS",
                true,
                "There is no PARAMETER “k” in Coefficients.",
            ),
        ] {
            let issue = (section, error, text.to_string());
            assert!(all.contains(&issue), "{issue:?} not in {all:?}");
        }
        // what stops the engine comes first
        assert!(all.windows(2).all(|w| w[0].1 || !w[1].1));
        let start = texts("[SPECIES]\n BULK X MG\n[PIPES]\n RATE X -X\n[TANKS]\n RATE X -X\n");
        assert_eq!(
            start,
            [(
                "QUALITY",
                false,
                "No initial value, starting from 0: X".to_string()
            )]
        );
    }

    #[test]
    fn a_report_of_another_network_becomes_of_all() {
        let net = example();
        let mut file = MsxFile::new(
            "a.msx",
            "[REPORT]\n NODES C none ;two nodes\n LINKS 5\n PAGESIZE 10\n",
        );
        assert!(check(&file, &net).iter().any(MsxIssue::not_in_network));
        report_all(&mut file, &net);
        assert!(!check(&file, &net).iter().any(MsxIssue::not_in_network));
        // what the network has stays as it is
        assert_eq!(
            file.entries("REPORT"),
            [["NODES", "ALL"], ["LINKS", "5"], ["PAGESIZE", "10"]]
        );
        assert!(!file.text.contains("two nodes"));
    }
}
