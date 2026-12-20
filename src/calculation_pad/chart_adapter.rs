//! Shared checked chart adapter for current Calculation Pad snapshots.
use super::{
    ChartDataset, ChartDefinition, ChartKind, ChartReferenceValue, ChartSource,
    ChartVectorReference, DistributionBins, DistributionDefinition, EvaluationBasis, LineOutcome,
    ResolvedReferenceLine, SensitivityBasis, SensitivityTable, SessionEvaluation,
};
#[derive(Clone, Debug, PartialEq)]
pub enum ChartStamp {
    Evaluation(EvaluationBasis),
    Sensitivity(SensitivityBasis),
    SensitivityWithEvaluation(SensitivityBasis, EvaluationBasis),
}
#[derive(Clone)]
pub struct ChartRuntime {
    pub evaluation: Option<std::sync::Arc<SessionEvaluation>>,
    pub table: Option<std::sync::Arc<SensitivityTable>>,
    pub basis: Option<EvaluationBasis>,
}
pub fn chart_stamp(runtime: &ChartRuntime, definition: &ChartDefinition) -> Option<ChartStamp> {
    let evaluation = || {
        runtime
            .evaluation
            .as_ref()
            .filter(|value| Some(value.basis) == runtime.basis)
    };
    if matches!(
        definition.kind,
        ChartKind::Histogram | ChartKind::Cumulative
    ) {
        return evaluation().map(|value| ChartStamp::Evaluation(value.basis));
    }
    match &definition.source {
        ChartSource::Vectors { .. } => {
            evaluation().map(|value| ChartStamp::Evaluation(value.basis))
        }
        ChartSource::Sensitivity { .. } => {
            let table = runtime.table.as_ref()?;
            if definition
                .options
                .references
                .iter()
                .any(|reference| matches!(reference.value, ChartReferenceValue::Named(_)))
            {
                let evaluation = evaluation()?;
                if table.basis.document != evaluation.basis.document
                    || table.basis.incarnation != evaluation.basis.incarnation
                    || table.basis.revision != evaluation.basis.revision
                {
                    return None;
                }
                Some(ChartStamp::SensitivityWithEvaluation(
                    table.basis.clone(),
                    evaluation.basis,
                ))
            } else {
                Some(ChartStamp::Sensitivity(table.basis.clone()))
            }
        }
    }
}

pub fn resolve_references(
    runtime: &ChartRuntime,
    definition: &ChartDefinition,
) -> Result<Vec<ResolvedReferenceLine>, String> {
    let mut resolved = Vec::new();
    for reference in &definition.options.references {
        let ChartReferenceValue::Named(name) = &reference.value else {
            continue;
        };
        let evaluation = runtime
            .evaluation
            .as_ref()
            .filter(|evaluation| Some(evaluation.basis) == runtime.basis)
            .ok_or("Current chart reference results are unavailable or outdated.")?;
        if evaluation.diagnostic.is_some() {
            return Err("Current chart reference evaluation failed.".into());
        }
        let binding = evaluation
            .final_bindings
            .get(name)
            .ok_or_else(|| format!("Chart reference '{name}' is unavailable."))?;
        let LineOutcome::Value(value) = &binding.outcome else {
            return Err(format!("Chart reference '{name}' failed or has no value."));
        };
        let value = crate::calculation_pad::scalar_reference_coordinate(value)
            .map_err(|error| format!("Chart reference '{name}': {error}"))?;
        resolved.push(ResolvedReferenceLine {
            id: reference.id,
            value,
        });
    }
    Ok(resolved)
}

pub fn chart_data(
    runtime: &ChartRuntime,
    definition: &ChartDefinition,
) -> Result<(ChartStamp, ChartDataset), String> {
    let stamp = chart_stamp(runtime, definition).ok_or("Chart data is unavailable or outdated.")?;
    resolve_references(runtime, definition)?;
    let mut dataset = if matches!(
        definition.kind,
        ChartKind::Histogram | ChartKind::Cumulative
    ) {
        definition.validate_distribution()?;
        let distribution = definition
            .distribution
            .as_ref()
            .ok_or("Choose a distribution vector.")?;
        let evaluation = runtime
            .evaluation
            .as_ref()
            .filter(|evaluation| Some(evaluation.basis) == runtime.basis)
            .ok_or("Current distribution results are unavailable or outdated.")?;
        let (label, outcome) = resolve_source(evaluation, &distribution.vector)?;
        let LineOutcome::Value(crate::calculation_pad::CalculationValue::Vector(vector)) = outcome
        else {
            return Err(format!(
                "{} is not a numeric vector.",
                reference_label(&distribution.vector)
            ));
        };
        if definition.kind == ChartKind::Histogram {
            ChartDataset::from_histogram(label, vector.components(), distribution)?
        } else {
            ChartDataset::from_cumulative(label, vector.components())?
        }
    } else {
        match &definition.source {
            ChartSource::Vectors { x, y } => {
                let evaluation = runtime
                    .evaluation
                    .as_ref()
                    .filter(|evaluation| Some(evaluation.basis) == runtime.basis)
                    .ok_or("Current vector results are unavailable or outdated.")?;
                let x = x
                    .as_ref()
                    .map(|reference| resolve_vector(evaluation, reference))
                    .transpose()
                    .map_err(|error| format!("X vector: {error}"))?
                    .map(|(_, values)| values);
                let vectors = y
                    .iter()
                    .map(|reference| resolve_vector(evaluation, reference))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|error| format!("Y vector: {error}"))?;
                ChartDataset::from_vectors(x, &vectors)?
            }
            ChartSource::Sensitivity { outputs } => {
                let table = runtime
                    .table
                    .as_ref()
                    .ok_or("The current sensitivity table is unavailable.")?;
                let columns = outputs
                    .iter()
                    .map(|name| {
                        table
                            .basis
                            .definition
                            .outputs
                            .iter()
                            .position(|output| output == name)
                    })
                    .collect::<Option<Vec<_>>>()
                    .ok_or("A selected sensitivity output is unavailable.")?;
                ChartDataset::from_sensitivity(table, &columns)?
            }
        }
    };
    if !definition.x_label.is_empty() {
        dataset.x_label = definition.x_label.clone();
    }
    if !definition.y_label.is_empty() {
        dataset.y_label = definition.y_label.clone();
    }
    if !matches!(
        definition.kind,
        ChartKind::Histogram | ChartKind::Cumulative
    ) {
        for (generated, saved) in dataset.bar_labels.iter_mut().zip(&definition.bar_labels) {
            generated.clone_from(saved);
        }
        for (index, series) in dataset.series.iter_mut().enumerate() {
            series.visible = !definition.hidden.contains(&index);
        }
    }
    Ok((stamp, dataset))
}

fn vector_values(outcome: &LineOutcome) -> Option<&[f64]> {
    match outcome {
        LineOutcome::Value(crate::calculation_pad::CalculationValue::Vector(vector)) => {
            Some(vector.components())
        }
        LineOutcome::Value(crate::calculation_pad::CalculationValue::Sequence(sequence)) => {
            Some(sequence.values())
        }
        _ => None,
    }
}

pub fn reference_label(reference: &ChartVectorReference) -> String {
    match reference {
        ChartVectorReference::Physical(id) => format!("row #{}", id.get()),
        ChartVectorReference::Named { name } => name.clone(),
    }
}

pub fn vector_choices(evaluation: &SessionEvaluation) -> Vec<(ChartVectorReference, String)> {
    let mut named = evaluation
        .final_bindings
        .iter()
        .filter_map(|(name, binding)| {
            vector_values(&binding.outcome).map(|values| {
                (
                    ChartVectorReference::Named { name: name.clone() },
                    format!("{name} ({} values)", values.len()),
                )
            })
        })
        .collect::<Vec<_>>();
    named.sort_by(|a, b| a.1.cmp(&b.1));
    named.extend(evaluation.lines.iter().filter_map(|line| {
        vector_values(&line.outcome).map(|values| {
            let name = line
                .assignment_name
                .as_ref()
                .map_or(String::new(), |name| format!(" · {name}"));
            (
                ChartVectorReference::Physical(line.id),
                format!("r{}{name} ({} values)", line.line_index + 1, values.len()),
            )
        })
    }));
    named
}

pub fn distribution_vector_choices(
    evaluation: &SessionEvaluation,
) -> Vec<(ChartVectorReference, String)> {
    let mut named = evaluation
        .final_bindings
        .iter()
        .filter_map(|(name, binding)| match &binding.outcome {
            LineOutcome::Value(crate::calculation_pad::CalculationValue::Vector(vector)) => Some((
                ChartVectorReference::Named { name: name.clone() },
                format!("{name} ({} values)", vector.components().len()),
            )),
            _ => None,
        })
        .collect::<Vec<_>>();
    named.sort_by(|a, b| a.1.cmp(&b.1));
    named.extend(
        evaluation
            .lines
            .iter()
            .filter_map(|line| match &line.outcome {
                LineOutcome::Value(crate::calculation_pad::CalculationValue::Vector(vector)) => {
                    let name = line
                        .assignment_name
                        .as_ref()
                        .map_or(String::new(), |name| format!(" · {name}"));
                    Some((
                        ChartVectorReference::Physical(line.id),
                        format!(
                            "r{}{name} ({} values)",
                            line.line_index + 1,
                            vector.components().len()
                        ),
                    ))
                }
                _ => None,
            }),
    );
    named
}

pub fn validate_histogram_bins(
    runtime: &ChartRuntime,
    definition: &DistributionDefinition,
    bins: DistributionBins,
) -> Result<(), String> {
    if !matches!(bins, DistributionBins::Width { .. }) {
        return Ok(());
    }
    let evaluation = runtime
        .evaluation
        .as_ref()
        .filter(|evaluation| Some(evaluation.basis) == runtime.basis)
        .ok_or("Current distribution results are unavailable or outdated.")?;
    let (label, outcome) = resolve_source(evaluation, &definition.vector)?;
    let LineOutcome::Value(crate::calculation_pad::CalculationValue::Vector(vector)) = outcome
    else {
        return Err("The distribution source is not a numeric vector.".into());
    };
    let mut candidate = definition.clone();
    candidate.bins = bins;
    ChartDataset::from_histogram(label, vector.components(), &candidate).map(|_| ())
}

fn resolve_vector<'a>(
    evaluation: &'a SessionEvaluation,
    reference: &'a ChartVectorReference,
) -> Result<(&'a str, &'a [f64]), String> {
    let (label, outcome) = resolve_source(evaluation, reference)?;
    let values = vector_values(outcome).ok_or_else(|| {
        format!(
            "{} is not a vector or sequence.",
            reference_label(reference)
        )
    })?;
    Ok((label, values))
}

fn resolve_source<'a>(
    evaluation: &'a SessionEvaluation,
    reference: &'a ChartVectorReference,
) -> Result<(&'a str, &'a LineOutcome), String> {
    let (label, outcome) = match reference {
        ChartVectorReference::Named { name } => {
            let binding = evaluation
                .final_bindings
                .get(name)
                .ok_or_else(|| format!("named source '{name}' is unavailable."))?;
            (name.as_str(), &binding.outcome)
        }
        ChartVectorReference::Physical(id) => {
            let line = evaluation
                .lines
                .iter()
                .find(|line| line.id == *id)
                .ok_or_else(|| format!("physical source #{} is unavailable.", id.get()))?;
            (
                line.assignment_name.as_deref().unwrap_or("vector"),
                &line.outcome,
            )
        }
    };
    if matches!(outcome, LineOutcome::Error(_)) {
        return Err(format!("{} failed.", reference_label(reference)));
    }
    Ok((label, outcome))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calculation_pad::{CalculationPadSession, ChartView, DistributionScale};
    use crate::platform::app_data::AppDataRoot;

    #[test]
    fn current_sources_and_distribution_reject_stale_evaluation() {
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_path(dir.path().to_path_buf());
        let mut session = CalculationPadSession::new(&root);
        session
            .replace_source("samples = [1, 2, 2, 4]\nother = 3")
            .unwrap();
        session.evaluation();
        let mut runtime = ChartRuntime {
            evaluation: session.shared_evaluation(),
            basis: session.evaluation_basis(),
            table: None,
        };
        let choices = vector_choices(runtime.evaluation.as_ref().unwrap());
        assert!(
            choices.iter().any(
                |(r, _)| matches!(r, ChartVectorReference::Named { name } if name == "samples")
            )
        );
        assert!(
            !choices
                .iter()
                .any(|(r, _)| matches!(r, ChartVectorReference::Named { name } if name == "other"))
        );
        let mut definition = ChartDefinition {
            source: ChartSource::Vectors {
                x: None,
                y: vec![ChartVectorReference::Named {
                    name: "samples".into(),
                }],
            },
            kind: ChartKind::Line,
            x_label: String::new(),
            y_label: String::new(),
            hidden: vec![],
            bar_labels: vec![],
            distribution: None,
            options: Default::default(),
        };
        let (_, data) = chart_data(&runtime, &definition).unwrap();
        let scene = data
            .scene_for_definition(&definition, ChartView::default(), 640, 400)
            .unwrap()
            .unwrap();
        let hit = &scene.hits[0];
        assert_eq!(scene.hit(hit.position, 0.).unwrap().raw_y, hit.raw_y);
        definition.kind = ChartKind::Histogram;
        definition.distribution = Some(DistributionDefinition {
            vector: ChartVectorReference::Named {
                name: "samples".into(),
            },
            bins: DistributionBins::Count { count: 2 },
            scale: DistributionScale::Percentage,
        });
        assert!(
            chart_data(&runtime, &definition)
                .unwrap()
                .1
                .distribution
                .is_some()
        );
        session.replace_source("samples = [5, 6]").unwrap();
        runtime.basis = session.evaluation_basis();
        assert!(chart_stamp(&runtime, &definition).is_none());
        assert!(chart_data(&runtime, &definition).is_err());
    }
}
