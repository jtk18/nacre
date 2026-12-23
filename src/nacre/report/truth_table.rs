//! Truth tables for the conditions on a line, as `cover`'s HTML reports show
//! them: one table per expression, with a condition nested in another
//! (`$a || $b && $c`) merged into the table of the outer one.

use crate::cover::model::Outcomes;

/// An operand's value; `None` is "don't care" (it wasn't evaluated).
type Input = Option<bool>;

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub inputs: Vec<Input>,
    pub result: bool,
    pub covered: bool,
}

impl Row {
    fn key(&self) -> String {
        let v: Vec<&str> = self.inputs.iter().map(|i| show(*i)).collect();
        v.join(" ")
    }
}

pub fn show(i: Input) -> &'static str {
    match i {
        Some(false) => "0",
        Some(true) => "1",
        None => "X",
    }
}

#[derive(Debug, Clone)]
pub struct Table {
    pub rows: Vec<Row>,
    pub expr: String,
    left: String,
    right: String,
}

/// More conditions than this on one line and Devel::Cover shows no table.
const MAX_CONDITIONS: usize = 16;

fn primitive(type_: &str, counts: &[u64]) -> Option<Vec<Row>> {
    const F: Input = Some(false);
    const T: Input = Some(true);
    let shape: Vec<(Vec<Input>, bool)> = match type_ {
        "and_2" | "or_2" => vec![(vec![F], false), (vec![T], true)],
        "and_3" => vec![
            (vec![F, None], false),
            (vec![T, F], false),
            (vec![T, T], true),
        ],
        "or_3" => vec![
            (vec![F, F], false),
            (vec![F, T], true),
            (vec![T, None], true),
        ],
        "xor_4" => vec![
            (vec![F, F], false),
            (vec![F, T], true),
            (vec![T, F], true),
            (vec![T, T], false),
        ],
        _ => return None,
    };
    let mut hit: Vec<bool> = counts.iter().map(|c| *c > 0).collect();
    if type_.starts_with("or_") {
        hit.reverse();
    }
    Some(
        shape
            .into_iter()
            .enumerate()
            .map(|(i, (inputs, result))| Row {
                inputs,
                result,
                covered: hit.get(i).copied().unwrap_or(false),
            })
            .collect(),
    )
}

/// Put `inner` in place of `outer`'s last operand.
fn right_merge(outer: &[Row], inner: &[Row]) -> Vec<Row> {
    let width = inner.first().map_or(0, |r| r.inputs.len());
    let mut out = Vec::new();
    for o in outer {
        let (last, rest) = o.inputs.split_last().expect("a row has inputs");
        match last {
            None => out.push(Row {
                inputs: [rest, &vec![None; width]].concat(),
                ..o.clone()
            }),
            Some(want) => out.extend(inner.iter().filter(|i| i.result == *want).map(|i| Row {
                inputs: [rest, &i.inputs].concat(),
                result: o.result,
                covered: o.covered && i.covered,
            })),
        }
    }
    out
}

/// Put `inner` in place of `outer`'s first operand.
fn left_merge(outer: &[Row], inner: &[Row]) -> Vec<Row> {
    let mut out = Vec::new();
    for o in outer {
        let (first, rest) = o.inputs.split_first().expect("a row has inputs");
        let right_matters = rest.iter().any(Option::is_some);
        let want = first.unwrap_or(false);
        out.extend(inner.iter().filter(|i| i.result == want).map(|i| Row {
            inputs: [&i.inputs, rest].concat(),
            result: o.result,
            covered: i.covered && (o.covered || !right_matters),
        }));
    }
    out
}

/// Merge conditions that are operands of others. The order of the attempts
/// decides the order of the tables, so it follows Devel::Cover's.
fn merge(mut ops: Vec<Table>) -> Vec<Table> {
    let mut rotations = 0;
    while ops.len() > 1 {
        let mut merged = None;
        for i in 1..ops.len() {
            if ops[0].expr == ops[i].left {
                ops[i].rows = left_merge(&ops[i].rows, &ops[0].rows);
                ops[0] = ops[i].clone();
            } else if ops[0].expr == ops[i].right {
                ops[i].rows = right_merge(&ops[i].rows, &ops[0].rows);
                ops[0] = ops[i].clone();
            } else if ops[i].expr == ops[0].left {
                ops[0].rows = left_merge(&ops[0].rows, &ops[i].rows);
            } else if ops[i].expr == ops[0].right {
                ops[0].rows = right_merge(&ops[0].rows, &ops[i].rows);
            } else {
                continue;
            }
            merged = Some(i);
            break;
        }
        match merged {
            Some(i) => {
                ops.remove(i);
                rotations = 0;
            }
            None => {
                ops.rotate_right(1);
                rotations += 1;
                if rotations > ops.len() {
                    break;
                }
            }
        }
    }
    ops
}

/// The tables for one line's conditions.
pub fn tables(conditions: &[Outcomes]) -> Vec<Table> {
    if conditions.len() > MAX_CONDITIONS {
        return Vec::new();
    }
    let text = |s: &Option<String>| s.clone().unwrap_or_default();
    let ops = conditions
        .iter()
        .filter_map(|c| {
            let (left, right) = (text(&c.left), text(&c.right));
            Some(Table {
                rows: primitive(c.type_.as_deref().unwrap_or(""), &c.counts)?,
                expr: format!("{left} {} {right}", text(&c.op)),
                left,
                right,
            })
        })
        .collect();
    let mut ts = merge(ops);
    for t in &mut ts {
        t.rows.sort_by_key(Row::key);
    }
    ts
}

impl Table {
    pub fn percentage(&self) -> f64 {
        let covered = self.rows.iter().filter(|r| r.covered).count();
        if covered == self.rows.len() {
            100.0
        } else {
            100.0 * covered as f64 / self.rows.len() as f64
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cond(left: &str, op: &str, right: &str, type_: &str, counts: &[u64]) -> Outcomes {
        Outcomes {
            counts: counts.to_vec(),
            left: Some(left.into()),
            op: Some(op.into()),
            right: Some(right.into()),
            type_: Some(type_.into()),
            ..Default::default()
        }
    }

    fn lines(t: &Table) -> Vec<String> {
        t.rows
            .iter()
            .map(|r| format!("{}|{}|{}", r.key(), r.result as u8, r.covered as u8))
            .collect()
    }

    #[test]
    fn nested_conditions_make_one_table() {
        let t = tables(&[
            cond("$a", "||", "$c && $d", "or_3", &[1, 1, 0]),
            cond("$c", "&&", "$d", "and_3", &[1, 0, 1]),
        ]);
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].expr, "$a || $c && $d");
        assert_eq!(
            lines(&t[0]),
            ["0 0 X|0|0", "0 1 0|0|0", "0 1 1|1|1", "1 X X|1|1"]
        );
        assert_eq!(t[0].percentage(), 50.0);
    }

    #[test]
    fn unrelated_conditions_stay_apart() {
        let t = tables(&[
            cond("$a", "&&", "$b", "and_3", &[1, 1, 1]),
            cond("$x", "||", "1", "or_2", &[0, 1]),
        ]);
        assert_eq!(t.len(), 2);
        let x = t.iter().find(|t| t.left == "$x").unwrap();
        assert_eq!(lines(x), ["0|0|1", "1|1|0"]);
    }

    #[test]
    fn too_many_conditions() {
        let c = cond("$a", "&&", "$b", "and_3", &[1, 1, 1]);
        assert!(tables(&vec![c; 17]).is_empty());
    }
}
