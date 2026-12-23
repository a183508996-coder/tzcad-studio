// SPDX-License-Identifier: GPL-3.0-or-later
use behin_dwg::{Drawing, acis};
use serde::Serialize;
use std::{collections::BTreeMap, fs::File};

#[derive(Serialize)]
struct Outline {
    lines: Vec<Vec<[f64; 2]>>,
    incomplete: bool,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let input = args
        .next()
        .ok_or("usage: tzcad-acis input.dwg output.json")?;
    let output = args
        .next()
        .ok_or("usage: tzcad-acis input.dwg output.json")?;
    let drawing = Drawing::open(input)?;
    let storage = drawing.data_storage().transpose()?;
    let mut found = BTreeMap::new();
    for object in drawing
        .entities()
        .filter(|o| matches!(o.type_name.as_str(), "REGION" | "BODY"))
    {
        let Some(bytes) = drawing.modeller_data(object, storage.as_ref()) else {
            continue;
        };
        let Ok(records) = acis::parse(&bytes) else {
            continue;
        };
        let edges = records
            .iter()
            .filter(|r| matches!(r.name.as_str(), "edge" | "tedge-edge"))
            .count();
        let wires = acis::wires(&records);
        let finite = |points: &Vec<[f64; 3]>| points.iter().flatten().all(|p| p.is_finite());
        let incomplete = edges != wires.len()
            || wires.iter().any(|(p, _)| !finite(p))
            || records.iter().any(|r| {
                r.name.ends_with("-curve")
                    && !matches!(r.name.as_str(), "straight-curve" | "ellipse-curve")
            });
        let lines: Vec<_> = wires
            .into_iter()
            .filter(|(p, _)| {
                p.len() >= 2 && finite(p) && p.windows(2).any(|w| w[0][..2] != w[1][..2])
            })
            .map(|(p, _)| p.into_iter().map(|[x, y, _]| [x, y]).collect())
            .collect();
        if !lines.is_empty() {
            found.insert(object.handle.value, Outline { lines, incomplete });
        }
    }
    serde_json::to_writer(File::create(output)?, &found)?;
    Ok(())
}
