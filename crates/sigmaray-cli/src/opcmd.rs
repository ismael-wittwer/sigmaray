//! Op subcommands generated from the registry: one per generator, flags from its ports and params schema.

use std::collections::HashSet;

use clap::{Arg, ArgAction, ArgMatches, Command};
use serde_json::{Map, Value as Json};
use sigmaray_api::OpRequest;
use sigmaray_core::{Error, Result};
use sigmaray_sdk::{Generator, PortType, schema};

/// Flags owned by every op command; params/ports with these names get a `param-`/`in-` prefix.
const RESERVED: &[&str] = &[
    "output-dir",
    "outputs",
    "ext",
    "bit-depth",
    "name",
    "template",
    "seed",
    "params",
    "set",
    "dry-run",
    "preview",
    "help",
    "json",
    "events",
    "device",
    "overwrite",
    "skip-existing",
    "quiet",
    "verbose",
];

fn flag_name(name: &str) -> String {
    name.replace('_', "-")
}

fn enum_values(root: &Json, prop: &Json) -> Vec<String> {
    let prop = schema::resolve(root, prop);
    if let Some(e) = prop.get("enum").and_then(Json::as_array) {
        return e.iter().filter_map(Json::as_str).map(String::from).collect();
    }
    // schemars emits `{const}` for documented variants and groups the rest under `{enum}`.
    let variants = prop.get("oneOf").or_else(|| prop.get("anyOf")).and_then(Json::as_array);
    variants
        .map(|a| {
            a.iter()
                .flat_map(|v| match (v.get("const"), v.get("enum").and_then(Json::as_array)) {
                    (Some(c), _) => c.as_str().map(String::from).into_iter().collect::<Vec<_>>(),
                    (None, Some(e)) => e.iter().filter_map(Json::as_str).map(String::from).collect(),
                    _ => vec![],
                })
                .collect()
        })
        .unwrap_or_default()
}

pub struct OpFlags {
    /// (arg id, param key)
    params: Vec<(String, String)>,
    /// (arg id, port name)
    ports: Vec<(String, String)>,
    /// File ports in positional order.
    positional_ports: Vec<String>,
}

pub fn build(g: &dyn Generator) -> (Command, OpFlags) {
    let d = g.descriptor();
    let about = d.name.clone();
    let long_about = if d.description.is_empty() { about.clone() } else { format!("{about}. {}", d.description) };
    let mut after = String::new();
    if !d.examples.is_empty() {
        after.push_str("Examples:\n");
        for ex in &d.examples {
            after.push_str(&format!("  # {}\n  {}\n", ex.description, ex.cli));
        }
    }
    let mut cmd = Command::new(d.id.clone()).about(about).long_about(long_about).visible_aliases(d.aliases.clone()).after_help(after).next_help_heading("Inputs");

    let mut taken: HashSet<String> = RESERVED.iter().map(|s| s.to_string()).collect();
    let mut flags = OpFlags { params: vec![], ports: vec![], positional_ports: vec![] };

    let mut file_ports: Vec<_> = d.inputs.iter().filter(|p| matches!(p.ty, PortType::Image | PortType::Mesh)).collect();
    file_ports.sort_by_key(|p| !p.required);
    flags.positional_ports = file_ports.iter().map(|p| p.name.clone()).collect();
    if !flags.positional_ports.is_empty() {
        cmd = cmd.arg(Arg::new("FILES").num_args(0..=flags.positional_ports.len()).help(format!("Input files, in order: {}", flags.positional_ports.join(", "))));
    }
    for p in &d.inputs {
        let mut long = flag_name(&p.name);
        if taken.contains(&long) {
            long = format!("in-{long}");
        }
        taken.insert(long.clone());
        let id = format!("port:{}", p.name);
        let mut help = match p.ty {
            PortType::Image => format!("{} image{}", p.kind.map(|k| k.as_str()).unwrap_or("input"), if p.required { " (required)" } else { "" }),
            PortType::Mesh => format!("Mesh file{}", if p.required { " (required)" } else { "" }),
            _ => format!("{:?} value", p.ty),
        };
        if !p.description.is_empty() {
            help = format!("{help}: {}", p.description);
        }
        cmd = cmd.arg(Arg::new(id.clone()).long(long).value_name("PATH").help(help));
        flags.ports.push((id, p.name.clone()));
    }

    let s = g.params_schema();
    let defaults = g.default_params();
    cmd = cmd.next_help_heading("Parameters");
    if let Some(props) = s.get("properties").and_then(Json::as_object) {
        for (key, prop) in props {
            let mut long = flag_name(key);
            if taken.contains(&long) {
                long = format!("param-{long}");
            }
            taken.insert(long.clone());
            let id = format!("param:{key}");
            let resolved = schema::resolve(&s, prop);
            let mut help = prop.get("description").or_else(|| resolved.get("description")).and_then(Json::as_str).unwrap_or("").replace('\n', " ");
            if let Some(def) = defaults.get(key).filter(|v| !v.is_null()) {
                help = format!("{help} [default: {def}]");
            }
            if let (Some(lo), Some(hi)) = (prop.get("minimum"), prop.get("maximum")) {
                help = format!("{help} [range: {lo}..{hi}]");
            }
            let ty = schema::json_type(&s, prop);
            if ty.as_deref() == Some("array") {
                let items = resolved.get("items").cloned().unwrap_or(Json::Null);
                let values = enum_values(&s, &items);
                if !values.is_empty() {
                    help = format!("{help} [comma-separated: {}]", values.join(", "));
                }
            }
            let mut arg = Arg::new(id.clone()).long(long.clone()).help(help.trim().to_string());
            if long.contains('-') {
                arg = arg.alias(key.clone());
            }
            if let Some(a) = prop.get("x-cli-alias").or_else(|| resolved.get("x-cli-alias")).and_then(Json::as_str).filter(|a| !taken.contains(*a)) {
                taken.insert(a.to_string());
                arg = arg.visible_alias(a.to_string());
            }
            arg = match ty.as_deref() {
                Some("boolean") => arg.num_args(0..=1).require_equals(true).default_missing_value("true").value_name("BOOL"),
                Some(t) => {
                    let values = enum_values(&s, prop);
                    let arg = arg.value_name(t.to_uppercase());
                    if values.is_empty() { arg } else { arg.value_parser(clap::builder::PossibleValuesParser::new(values)).value_name("CHOICE") }
                }
                None => arg.value_name("JSON"),
            };
            cmd = cmd.arg(arg);
            flags.params.push((id, key.clone()));
        }
    }

    cmd = cmd
        .next_help_heading("Output")
        .arg(Arg::new("output-dir").short('o').long("output-dir").value_name("DIR").help("Output directory [default: next to the first input]"))
        .arg(Arg::new("outputs").long("outputs").value_name("PORTS").value_delimiter(',').help(format!(
            "Output ports to write [default: all image outputs: {}]",
            d.outputs.iter().filter(|o| o.ty == PortType::Image).map(|o| o.name.as_str()).collect::<Vec<_>>().join(", ")
        )))
        .arg(Arg::new("ext").long("ext").value_name("EXT").help("File format: png, jpg, tif, exr, hdr, tga, webp, bmp, dds [default: per map kind]"))
        .arg(Arg::new("bit-depth").long("bit-depth").value_parser(["8", "16", "32"]).help("Bit depth [default: per map kind]"))
        .arg(Arg::new("name").long("name").value_name("NAME").help("Base file name for {name} [default: input file stem]"))
        .arg(Arg::new("template").long("template").value_name("TPL").help("File name template; {name}, {port}, {kind}, {ext} [default: {name}_{port}.{ext}]"))
        .next_help_heading("Advanced")
        .arg(Arg::new("params").long("params").value_name("JSON|@FILE").help("All params as a JSON object (or @file.json); flags override"))
        .arg(Arg::new("set").long("set").value_name("KEY=VALUE").action(ArgAction::Append).help("Set a param by key (repeatable)"))
        .arg(Arg::new("seed").long("seed").value_parser(clap::value_parser!(u64)).help("Random seed"))
        .arg(Arg::new("dry-run").long("dry-run").action(ArgAction::SetTrue).help("Validate and print the plan without running"));
    (cmd, flags)
}

pub fn request(g: &dyn Generator, flags: &OpFlags, m: &ArgMatches) -> Result<OpRequest> {
    let d = g.descriptor();
    let mut req = OpRequest::new(d.id.clone());
    if let Some(files) = m.get_many::<String>("FILES") {
        for (port, path) in flags.positional_ports.iter().zip(files) {
            req.inputs.insert(port.clone(), path.clone());
        }
    }
    for (id, port) in &flags.ports {
        if let Some(v) = m.get_one::<String>(id) {
            req.inputs.insert(port.clone(), v.clone());
        }
    }
    let missing: Vec<&str> = d.inputs.iter().filter(|p| p.required && !req.inputs.contains_key(&p.name)).map(|p| p.name.as_str()).collect();
    if !missing.is_empty() {
        return Err(Error::params(format!("missing required input(s): {}; pass them as positional files or --{}", missing.join(", "), flag_name(missing[0]))));
    }

    let s = g.params_schema();
    let mut params: Map<String, Json> = match m.get_one::<String>("params") {
        Some(raw) => {
            let text = match raw.strip_prefix('@') {
                Some(path) => std::fs::read_to_string(path).map_err(|e| Error::input(format!("{path}: {e}")))?,
                None => raw.clone(),
            };
            match serde_json::from_str(&text) {
                Ok(Json::Object(o)) => o,
                _ => return Err(Error::params("--params must be a JSON object")),
            }
        }
        None => Map::new(),
    };
    if let Some(sets) = m.get_many::<String>("set") {
        for kv in sets {
            let (k, v) = kv.split_once('=').ok_or_else(|| Error::params(format!("--set expects KEY=VALUE, got '{kv}'")))?;
            let k = k.trim().replace('-', "_");
            params.insert(k.clone(), schema::coerce_cli_value(&s, &k, v.trim())?);
        }
    }
    for (id, key) in &flags.params {
        if let Some(v) = m.get_one::<String>(id) {
            params.insert(key.clone(), schema::coerce_cli_value(&s, key, v)?);
        }
    }
    req.params = Json::Object(params);
    req.output_dir = m.get_one::<String>("output-dir").cloned();
    req.outputs = m.get_many::<String>("outputs").map(|v| v.cloned().collect()).unwrap_or_default();
    req.format = m.get_one::<String>("ext").cloned();
    req.bit_depth = m.get_one::<String>("bit-depth").map(|b| b.parse()).transpose().map_err(Error::params)?;
    req.name = m.get_one::<String>("name").cloned();
    req.template = m.get_one::<String>("template").cloned();
    req.seed = m.get_one::<u64>("seed").copied().unwrap_or(0);
    Ok(req)
}
