use std::fmt::Write;

use serde_json::Value as Json;
use sigmaray_sdk::{Registry, schema};

/// Markdown reference for every op, generated from the registry (`sigmaray docs ops`).
pub fn ops_markdown(registry: &Registry) -> String {
    let mut out = String::from("# Sigmaray op reference\n\nGenerated from the live registry by `sigmaray docs ops`. Do not edit by hand.\n\n");
    let ops = registry.list();
    let mut cats: Vec<_> = ops.iter().map(|g| g.descriptor().category).collect();
    cats.sort();
    cats.dedup();
    for cat in cats {
        let _ = writeln!(
            out,
            "- **{}**: {}",
            cat.as_str(),
            ops.iter().filter(|g| g.descriptor().category == cat).map(|g| format!("[`{0}`](#{1})", g.descriptor().id, anchor(&g.descriptor().id))).collect::<Vec<_>>().join(", ")
        );
    }
    out.push('\n');

    for g in &ops {
        let d = g.descriptor();
        let _ = writeln!(out, "## `{}`\n", d.id);
        let _ = writeln!(
            out,
            "**{}** · v{} · {}{}\n",
            d.name,
            d.version,
            d.category.as_str(),
            if d.aliases.is_empty() { String::new() } else { format!(" · aliases: {}", d.aliases.iter().map(|a| format!("`{a}`")).collect::<Vec<_>>().join(", ")) }
        );
        if !d.description.is_empty() {
            let _ = writeln!(out, "{}\n", d.description);
        }
        let mut flags = vec![];
        if d.preserves_tiling {
            flags.push("preserves tiling".to_string());
        }
        if !d.deterministic {
            flags.push("non-deterministic".to_string());
        }
        flags.extend(d.capabilities.iter().map(|c| format!("needs `{}`", serde_json::to_value(c).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default())));
        if let Some(l) = &d.license {
            flags.push(format!("license: {l}"));
        }
        if !flags.is_empty() {
            let _ = writeln!(out, "_{}_\n", flags.join(" · "));
        }

        out.push_str("| Port | Direction | Type | Kind | Description |\n|---|---|---|---|---|\n");
        for (dir, ports) in [("in", &d.inputs), ("out", &d.outputs)] {
            for p in ports {
                let _ = writeln!(
                    out,
                    "| `{}`{} | {dir} | {:?} | {} | {} |",
                    p.name,
                    if p.required { " *" } else { "" },
                    p.ty,
                    p.kind.map(|k| k.as_str()).unwrap_or(""),
                    p.description.replace('|', "\\|")
                );
            }
        }
        out.push('\n');

        let s = g.params_schema();
        if let Some(props) = s.get("properties").and_then(Json::as_object).filter(|p| !p.is_empty()) {
            out.push_str("| Param | Type | Default | Description |\n|---|---|---|---|\n");
            let defaults = g.default_params();
            for (k, prop) in props {
                let resolved = schema::resolve(&s, prop);
                let ty = match resolved.get("enum").and_then(Json::as_array) {
                    Some(e) => e.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(" \\| "),
                    None => {
                        let mut t = schema::json_type(&s, prop).unwrap_or_else(|| "any".into());
                        if let (Some(lo), Some(hi)) = (prop.get("minimum"), prop.get("maximum")) {
                            t.push_str(&format!(" [{lo}, {hi}]"));
                        }
                        t
                    }
                };
                let desc = prop.get("description").or_else(|| resolved.get("description")).and_then(Json::as_str).unwrap_or("").replace('\n', " ").replace('|', "\\|");
                let def = defaults.get(k).map(|v| format!("`{v}`")).unwrap_or_default();
                let _ = writeln!(out, "| `{k}` | {ty} | {def} | {desc} |");
            }
            out.push('\n');
        }

        for ex in &d.examples {
            let _ = writeln!(out, "{}:\n\n```sh\n{}\n```\n", ex.description, ex.cli);
        }
    }
    out
}

fn anchor(id: &str) -> String {
    id.replace('.', "")
}
