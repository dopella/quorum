use crate::engines::{Observed, Outcome, Status};

#[derive(Clone, Debug)]
pub struct Divergence {
    pub signature: String,
    pub summary: String,
}

fn same(a: &Outcome, b: &Outcome) -> bool {
    a.status == b.status && a.logs == b.logs && (a.status != Status::Ok || a.units == b.units)
}

fn first_difference(minority: &Outcome, majority: &Outcome) -> (String, String) {
    if minority.status != majority.status {
        let text = format!(
            "status {} vs {}",
            minority.status.label(),
            majority.status.label()
        );
        return ("status".into(), text);
    }
    if minority.logs != majority.logs {
        let at = minority
            .logs
            .iter()
            .zip(&majority.logs)
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| minority.logs.len().min(majority.logs.len()));
        let left = minority
            .logs
            .get(at)
            .map(String::as_str)
            .unwrap_or("<none>");
        let right = majority
            .logs
            .get(at)
            .map(String::as_str)
            .unwrap_or("<none>");
        return (
            "logs".into(),
            format!("log {at} differs: {left} vs {right}"),
        );
    }
    (
        "units".into(),
        format!("units {} vs {}", minority.units, majority.units),
    )
}

pub fn judge(observed: &[Observed]) -> Option<Divergence> {
    let mut groups: Vec<Vec<&Observed>> = Vec::new();
    for entry in observed {
        match groups
            .iter_mut()
            .find(|group| same(&group[0].outcome, &entry.outcome))
        {
            Some(group) => group.push(entry),
            None => groups.push(vec![entry]),
        }
    }
    if groups.len() < 2 {
        return None;
    }
    groups.sort_by_key(|group| std::cmp::Reverse(group.len()));
    let majority = &groups[0];
    let names = |group: &Vec<&Observed>| {
        group
            .iter()
            .map(|entry| entry.engine.as_str())
            .collect::<Vec<_>>()
            .join("+")
    };
    if groups.len() > 2 || groups[1].len() == majority.len() {
        let all = groups.iter().map(names).collect::<Vec<_>>().join(" | ");
        let (kind, _) = first_difference(&groups[1][0].outcome, &majority[0].outcome);
        return Some(Divergence {
            signature: format!("split {kind}"),
            summary: format!("no majority: {all}"),
        });
    }
    let minority = &groups[1];
    let (kind, detail) = first_difference(&minority[0].outcome, &majority[0].outcome);
    let signature = match kind.as_str() {
        "status" => format!(
            "{} {}",
            names(minority),
            detail.replace("status ", "status: ")
        ),
        other => format!(
            "{} {other} ({})",
            names(minority),
            minority[0].outcome.status.label()
        ),
    };
    Some(Divergence {
        signature,
        summary: format!(
            "{} disagrees with {}: {detail}",
            names(minority),
            names(majority)
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(engine: &str, status: Status, logs: &[&str]) -> Observed {
        Observed {
            engine: engine.into(),
            outcome: Outcome {
                status,
                units: 10,
                logs: logs.iter().map(|l| l.to_string()).collect(),
            },
        }
    }

    #[test]
    fn identical_outcomes_agree() {
        let all = [
            seen("lean", Status::Ok, &["a"]),
            seen("interp", Status::Ok, &["a"]),
            seen("jit", Status::Ok, &["a"]),
        ];
        assert!(judge(&all).is_none());
    }

    #[test]
    fn the_odd_engine_out_is_named() {
        let all = [
            seen("lean", Status::Ok, &["a"]),
            seen("interp", Status::AccessViolation, &[]),
            seen("jit", Status::AccessViolation, &[]),
        ];
        let found = judge(&all).unwrap();
        assert_eq!(found.signature, "lean status: ok vs access violation");
    }

    #[test]
    fn units_only_matter_when_the_program_finishes() {
        let mut a = seen("lean", Status::Budget, &[]);
        a.outcome.units = 1;
        let b = seen("interp", Status::Budget, &[]);
        assert!(judge(&[a, b]).is_none());
    }
}
