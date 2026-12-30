//! A picture of a network, as SVG.
use crate::{Edge, Kind, measure::path};
use std::fmt::Write;

/// Letters that XML keeps for itself.
fn plain(t: &str) -> String {
    t.chars()
        .filter(|c| !c.is_control())
        .map(|c| match c {
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            '&' => "&amp;".into(),
            c => c.to_string(),
        })
        .collect()
}

/// Operators with name and color, groups with title and color, and what joins them. References are dashed.
pub fn svg(boxes: &[([i64; 4], String, String)], groups: &[([i64; 4], String, String)], edges: &[Edge]) -> String {
    let all = || boxes.iter().chain(groups).map(|b| b.0);
    let low = [0, 1].map(|a| all().map(|b| b[a]).min().unwrap_or(0) - 60);
    let size = [0, 1].map(|a| all().map(|b| b[a] + b[a + 2]).max().unwrap_or(0) + 60 - low[a]);
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{} {} {} {}\" font-family=\"sans-serif\">\n<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"#1e1e1e\"/>\n",
        low[0], low[1], size[0], size[1], low[0], low[1], size[0], size[1]
    );
    for (b, title, color) in groups {
        let _ = writeln!(
            out,
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"8\" fill=\"{color}\" fill-opacity=\"0.35\" stroke=\"{color}\" stroke-width=\"3\"/>",
            b[0], b[1], b[2], b[3]
        );
        let _ = writeln!(out, "<text x=\"{}\" y=\"{}\" font-size=\"26\" fill=\"#ddd\">{}</text>", b[0] + 14, b[1] + 34, plain(title));
    }
    let only: Vec<[i64; 4]> = boxes.iter().map(|b| b.0).collect();
    for e in edges {
        let look = match e.kind {
            Kind::Wire => "stroke=\"#c8c8c8\" stroke-width=\"3\" stroke-opacity=\"0.8\"",
            Kind::Reference => "stroke=\"#d9a441\" stroke-width=\"2\" stroke-opacity=\"0.45\" stroke-dasharray=\"8 8\"",
            Kind::Under => "stroke=\"#6fb7ff\" stroke-width=\"3\"",
        };
        let _ = writeln!(out, "<path d=\"{}\" fill=\"none\" {look}/>", path(&only, e));
    }
    for (b, name, color) in boxes {
        let _ = writeln!(
            out,
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"5\" fill=\"{color}\" stroke=\"#111\" stroke-width=\"2\"/>",
            b[0], b[1], b[2], b[3]
        );
        let short: String = name.chars().take(18).collect();
        let _ = writeln!(out, "<text x=\"{}\" y=\"{}\" font-size=\"15\" fill=\"#111\">{}</text>", b[0] + 6, b[1] + b[3] - 8, plain(&short));
    }
    out + "</svg>\n"
}
