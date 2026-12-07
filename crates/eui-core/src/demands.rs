//! The demand categories of junctions.
//!
//! EPANET replaces the demand on a junction's own line with its first entry
//! in [DEMANDS]; further entries are added to it. The network keeps the two
//! places equal: the junction's fields always hold its primary demand.

use std::collections::HashSet;

use crate::network::{Network, NodeKind, RawSection, join_line, tokenize_line};

/// Columns of the primary demand in a junction's fields.
const BASE: usize = 1;
const PATTERN: usize = 2;

/// One category of water use at a junction.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DemandCategory {
    pub base: String,
    /// ID of its time pattern; empty for the default pattern.
    pub pattern: String,
    /// Its name, the comment of its [DEMANDS] line.
    pub name: String,
}

impl DemandCategory {
    fn line(&self, id: &str) -> String {
        let base = if self.base.is_empty() {
            "0"
        } else {
            &self.base
        };
        let mut tokens = vec![id.to_string(), base.to_string()];
        if !self.pattern.is_empty() {
            tokens.push(self.pattern.clone());
        }
        join_line(&tokens, &self.name)
    }
}

/// Whether a [DEMANDS] line is an entry of junction `id`. Lines of other
/// junctions are told apart without splitting them into tokens.
fn is_entry(line: &str, id: &str) -> bool {
    let l = line.trim_start();
    (l.starts_with(id) || l.starts_with('"')) && {
        let t = tokenize_line(l).0;
        t.len() >= 2 && t[0] == id
    }
}

impl Network {
    /// The demand categories of a junction, the primary one first.
    pub fn demands(&self, node: usize) -> Vec<DemandCategory> {
        let n = &self.nodes[node];
        let mut out: Vec<DemandCategory> = self
            .raw
            .iter()
            .filter(|s| s.name == "DEMANDS")
            .flat_map(|s| &s.lines)
            .filter(|l| is_entry(l, &n.id))
            .map(|l| {
                let (t, name) = tokenize_line(l);
                DemandCategory {
                    base: t[1].clone(),
                    pattern: t.get(2).cloned().unwrap_or_default(),
                    name,
                }
            })
            .collect();
        if out.is_empty() {
            out.push(DemandCategory {
                base: n.field(BASE).to_string(),
                pattern: n.field(PATTERN).to_string(),
                name: String::new(),
            });
        }
        out
    }

    /// Replaces the demand categories of a junction; with none left it has a
    /// demand of 0. A single demand without a name stays on the junction's
    /// own line, unless the junction is already listed in [DEMANDS].
    pub fn set_demands(&mut self, node: usize, demands: &[DemandCategory]) {
        let zero = [DemandCategory {
            base: "0".into(),
            ..Default::default()
        }];
        let demands = if demands.is_empty() { &zero } else { demands };
        self.set_primary_fields(node, &demands[0].base, &demands[0].pattern);
        let id = self.nodes[node].id.clone();
        let sec = self.raw.iter().position(|s| s.name == "DEMANDS");
        let first = sec.and_then(|s| self.raw[s].lines.iter().position(|l| is_entry(l, &id)));
        if first.is_none() && demands.len() == 1 && demands[0].name.is_empty() {
            return;
        }
        let sec = sec.unwrap_or_else(|| {
            self.raw.push(RawSection {
                name: "DEMANDS".into(),
                lines: Vec::new(),
            });
            self.raw.len() - 1
        });
        let lines = &mut self.raw[sec].lines;
        lines.retain(|l| !is_entry(l, &id));
        let at = first.unwrap_or(lines.len());
        lines.splice(at..at, demands.iter().map(|d| d.line(&id)));
    }

    /// Writes the primary demand in a junction's fields to its first entry in
    /// [DEMANDS], if it has one. To be called after changing those fields.
    pub fn write_primary_demand(&mut self, node: usize) {
        let n = &self.nodes[node];
        if n.kind != NodeKind::Junction {
            return;
        }
        if let Some(l) = self
            .raw
            .iter_mut()
            .filter(|s| s.name == "DEMANDS")
            .flat_map(|s| &mut s.lines)
            .find(|l| is_entry(l, &n.id))
        {
            *l = DemandCategory {
                base: n.field(BASE).to_string(),
                pattern: n.field(PATTERN).to_string(),
                name: tokenize_line(l).1,
            }
            .line(&n.id);
        }
    }

    /// Takes the primary demands listed in [DEMANDS] to the junctions' fields.
    pub(crate) fn read_primary_demands(&mut self) {
        let mut seen = HashSet::new();
        let mut primary = Vec::new();
        for t in self.raw_lines("DEMANDS").filter(|t| t.len() >= 2) {
            if let Some(i) = self.node_index(&t[0])
                && self.nodes[i].kind == NodeKind::Junction
                && seen.insert(i)
            {
                primary.push((i, t));
            }
        }
        for (i, t) in primary {
            self.set_primary_fields(i, &t[1], t.get(2).map_or("", String::as_str));
        }
    }

    fn set_primary_fields(&mut self, node: usize, base: &str, pattern: &str) {
        let f = &mut self.nodes[node].fields;
        if f.is_empty() {
            f.push("0".into()); // the elevation, which may be left out
        }
        if f.len() <= PATTERN {
            f.resize(PATTERN + 1, String::new());
        }
        f[BASE] = base.to_string();
        f[PATTERN] = pattern.to_string();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::props::{Element, PropKey};

    const INP: &str = "[JUNCTIONS]\n A 10\n AB 20 7 P9\n C\n D 5 3\n[RESERVOIRS]\n R 50\n\
        [DEMANDS]\n;Junction Demand Pattern Category\n A 0.01993 1 ;Homes\n AB 2\n A 4 2 ;Shops\n C 6\n";

    fn category(base: &str, pattern: &str, name: &str) -> DemandCategory {
        DemandCategory {
            base: base.into(),
            pattern: pattern.into(),
            name: name.into(),
        }
    }

    #[test]
    fn reads_the_demands_section() {
        let net = Network::from_inp(INP).unwrap();
        let get = |id: &str, key| net.get_prop(Element::Node(net.node_index(id).unwrap()), key);
        let shown = |id| {
            [
                PropKey::Field(1),
                PropKey::Field(2),
                PropKey::DemandCategories,
            ]
            .map(|k| get(id, k))
        };
        assert_eq!(shown("A"), ["0.01993", "1", "2"]);
        assert_eq!(shown("AB"), ["2", "", "1"], "replaces [JUNCTIONS]");
        assert_eq!(shown("C"), ["6", "", "1"]);
        assert_eq!(shown("D"), ["3", "", "1"]);
        assert_eq!(
            net.demands(0),
            [
                category("0.01993", "1", "Homes"),
                category("4", "2", "Shops")
            ]
        );
        assert_eq!(Network::from_inp(&net.to_inp()).unwrap(), net);
    }

    #[test]
    fn editing_the_primary_demand_reaches_the_demands_section() {
        let mut net = Network::from_inp(INP).unwrap();
        let a = Element::Node(0);
        net.set_prop(a, PropKey::Field(1), "9").unwrap();
        net.set_prop(a, PropKey::Field(2), "").unwrap();
        let back = Network::from_inp(&net.to_inp()).unwrap();
        assert_eq!(
            back.demands(0),
            [category("9", "", "Homes"), category("4", "2", "Shops")]
        );
        assert_eq!(back, net);
    }

    #[test]
    fn replaces_the_categories() {
        let mut net = Network::from_inp(INP).unwrap();
        let d = net.node_index("D").unwrap();
        // a single demand stays on the junction's line
        let before = net.raw.clone();
        net.set_demands(d, &[category("8", "1", "")]);
        assert_eq!(net.raw, before);
        assert_eq!(net.nodes[d].field(1), "8");
        // several are listed
        let two = [category("1", "", "Homes"), category("2", "1", "")];
        net.set_demands(d, &two);
        assert_eq!(net.demands(d), two);
        // none left
        net.set_demands(0, &[]);
        assert_eq!(net.demands(0), [category("0", "", "")]);
        let back = Network::from_inp(&net.to_inp()).unwrap();
        assert_eq!(back, net);
        assert_eq!(back.demands(d), two);
    }
}
