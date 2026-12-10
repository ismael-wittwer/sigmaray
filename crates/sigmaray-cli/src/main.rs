//! `sigmaray`: the command-line front-end. Every op in the registry is a subcommand; `--json`
//! switches all output to machine-readable JSON for agents, with stable exit codes.

mod batch;
mod keys;
mod models;
mod opcmd;
mod plugin;

use std::collections::HashMap;
use std::io::{IsTerminal, Write};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use clap::{Arg, ArgAction, ArgMatches, Command};
use serde_json::{Value as Json, json};
use sigmaray_api::{Engine, EngineConfig, ExitCode, error_json, exit_code, summarize};
use sigmaray_core::{Error, Result};
use sigmaray_gpu::DevicePreference;
use sigmaray_graph::{Event, EventSink, InputSpec, Overwrite, Recipe, RunOptions, RunResult};
use sigmaray_sdk::Registry;

const AGENT_HELP: &str = "\
For agents:
  --json            machine-readable result on stdout (logs go to stderr)
  --events ndjson   progress events on stderr
  discovery         sigmaray ops list --json | sigmaray ops describe <op> --json | sigmaray manifest
  servers           sigmaray mcp (stdio) | sigmaray serve (HTTP + /openapi.json)
  exit codes        0 ok, 1 error, 2 usage/params, 3 input, 4 output exists, 5 op failed,
                    6 cancelled, 7 plugin/model missing, 8 network/provider";

pub struct Global {
    pub json: bool,
    pub events: bool,
    pub quiet: bool,
    device: DevicePreference,
    overwrite: Overwrite,
}

fn builtin_registry() -> Registry {
    sigmaray_ops::link();
    sigmaray_ai::link();
    sigmaray_bake::link();
    Registry::from_inventory()
}

/// `--plugin-dir` values, scanned before clap runs because plugins add subcommands.
fn dev_plugin_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("SIGMARAY_PLUGIN_PATH").map(|v| std::env::split_paths(&v).collect()).unwrap_or_default();
    let args: Vec<String> = std::env::args().collect();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--plugin-dir" && i + 1 < args.len() {
            dirs.push(PathBuf::from(&args[i + 1]));
            i += 1;
        } else if let Some(v) = args[i].strip_prefix("--plugin-dir=") {
            dirs.push(PathBuf::from(v));
        }
        i += 1;
    }
    dirs
}

fn registry() -> (Registry, sigmaray_plugin_host::LoadReport) {
    let mut r = builtin_registry();
    let report = sigmaray_plugin_host::PluginManager::from_env().load_all(&mut r, &dev_plugin_dirs());
    (r, report)
}

fn cli(registry: &Registry) -> (Command, HashMap<String, opcmd::OpFlags>) {
    let mut cmd = Command::new("sigmaray")
        .version(env!("CARGO_PKG_VERSION"))
        .about("PBR map generation, seamless textures and high-to-low-poly baking")
        .after_help(AGENT_HELP)
        .subcommand_required(true)
        .arg_required_else_help(true)
        .args(global_args());

    let builtin = vec![
        Command::new("run")
            .about("Run a recipe (TOML or JSON node graph)")
            .arg(Arg::new("recipe").required(true).value_name("RECIPE"))
            .arg(Arg::new("input").short('i').long("input").value_name("NAME=PATH").action(ArgAction::Append).help("Override a recipe input"))
            .arg(Arg::new("output-dir").short('o').long("output-dir").value_name("DIR").help("Directory relative output paths resolve against [default: recipe dir]"))
            .arg(Arg::new("dry-run").long("dry-run").action(ArgAction::SetTrue).help("Validate and print the plan"))
            .arg(Arg::new("set").long("set").value_name("NODE.PARAM=VALUE").action(ArgAction::Append).help("Override a node param")),
        batch::command(),
        Command::new("ops")
            .about("List and describe ops")
            .subcommand_required(true)
            .subcommand(Command::new("list").about("List ops").arg(Arg::new("category").long("category").help("Filter by category")))
            .subcommand(Command::new("describe").about("Ports, params schema, defaults and examples").arg(Arg::new("op").required(true))),
        Command::new("schema")
            .about("Print JSON Schemas")
            .subcommand_required(true)
            .subcommand(Command::new("recipe").about("Recipe file schema"))
            .subcommand(Command::new("op").about("Params schema of an op").arg(Arg::new("op").required(true))),
        Command::new("manifest").about("Everything an agent needs in one JSON document"),
        Command::new("openapi").about("OpenAPI 3.1 document of the HTTP API"),
        Command::new("docs")
            .about("Generate documentation")
            .subcommand_required(true)
            .subcommand(Command::new("ops").about("Markdown op reference").arg(Arg::new("out").short('o').long("out").value_name("FILE")))
            .subcommand(Command::new("models").about("Markdown model and licence table").arg(Arg::new("out").short('o').long("out").value_name("FILE"))),
        Command::new("serve")
            .about("Run the local HTTP API")
            .arg(Arg::new("addr").long("addr").default_value("127.0.0.1:7878"))
            .arg(Arg::new("token").long("token").env("SIGMARAY_TOKEN").help("Require this bearer token"))
            .arg(Arg::new("allow-remote").long("allow-remote").action(ArgAction::SetTrue).help("Allow binding to non-loopback addresses (requires --token)")),
        Command::new("mcp").about("Run the MCP server on stdio"),
        Command::new("info").about("Version, device and registry information"),
        plugin::command(),
        models::command(),
        keys::command(),
    ];
    let reserved: Vec<String> = builtin.iter().map(|c| c.get_name().to_string()).collect();
    cmd = cmd.subcommands(builtin);

    let mut flags = HashMap::new();
    for g in registry.list() {
        let id = g.descriptor().id.clone();
        if reserved.contains(&id) {
            continue;
        }
        let (sub, f) = opcmd::build(g.as_ref());
        cmd = cmd.subcommand(sub.next_help_heading("Global"));
        flags.insert(id, f);
    }
    (cmd, flags)
}

fn global_args() -> Vec<Arg> {
    vec![
        Arg::new("json").long("json").global(true).action(ArgAction::SetTrue).help("Machine-readable JSON on stdout"),
        Arg::new("events").long("events").global(true).value_parser(["ndjson"]).help("Stream progress events as NDJSON on stderr"),
        Arg::new("device").long("device").global(true).value_parser(["auto", "gpu", "cpu"]).env("SIGMARAY_DEVICE").help("Compute device"),
        Arg::new("overwrite").long("overwrite").global(true).action(ArgAction::SetTrue).help("Replace existing output files"),
        Arg::new("skip-existing").long("skip-existing").global(true).action(ArgAction::SetTrue).conflicts_with("overwrite").help("Keep existing output files"),
        Arg::new("quiet").short('q').long("quiet").global(true).action(ArgAction::SetTrue).help("Only print errors"),
        Arg::new("verbose").short('v').long("verbose").global(true).action(ArgAction::Count).help("More logging (-vv for trace)"),
        Arg::new("plugin-dir").long("plugin-dir").global(true).value_name("DIR").action(ArgAction::Append).help("Also load the plugin in this folder (development)"),
    ]
}

fn main() {
    let (registry, load_report) = registry();
    let (cmd, flags) = cli(&registry);
    let wants_json = std::env::args().any(|a| a == "--json");
    let m = match cmd.try_get_matches() {
        Ok(m) => m,
        Err(e) => {
            use clap::error::ErrorKind::*;
            if wants_json && !matches!(e.kind(), DisplayHelp | DisplayVersion | DisplayHelpOnMissingArgumentOrSubcommand) {
                let msg = e.render().to_string();
                let first = msg.lines().next().unwrap_or("").trim_start_matches("error: ").to_string();
                println!("{}", json!({ "ok": false, "error": { "code": "usage", "message": first, "exit_code": 2 } }));
                std::process::exit(2);
            }
            e.exit();
        }
    };

    let verbose = m.get_count("verbose");
    let filter = std::env::var("SIGMARAY_LOG").unwrap_or_else(|_| match verbose {
        0 => "warn,wgpu_hal=error,wgpu_core=error".into(),
        1 => "info,sigmaray=debug".into(),
        _ => "trace".into(),
    });
    let _ = tracing_subscriber::fmt().with_writer(std::io::stderr).with_env_filter(filter).with_target(false).try_init();

    let g = Global {
        json: m.get_flag("json"),
        events: m.get_one::<String>("events").is_some(),
        quiet: m.get_flag("quiet"),
        device: m.get_one::<String>("device").and_then(|d| d.parse().ok()).unwrap_or_default(),
        overwrite: if m.get_flag("overwrite") {
            Overwrite::Replace
        } else if m.get_flag("skip-existing") {
            Overwrite::Skip
        } else {
            Overwrite::Error
        },
    };
    if !g.json && !g.quiet && m.subcommand_name() != Some("plugin") {
        for (id, e) in &load_report.errors {
            eprintln!("{} plugin {id}: {e}", paint("warning:", "33"));
        }
    }
    let ai = Arc::new(sigmaray_ai::AiServices::from_env());
    let engine = Engine::new(EngineConfig { device: g.device, registry: Some(registry), services: Some(ai.clone()), ..Default::default() });

    let code = match dispatch(&engine, &ai, &g, &m, &flags, &load_report) {
        Ok(()) => ExitCode::Ok,
        Err(e) => {
            if g.json {
                println!("{}", error_json(&e));
            } else {
                eprintln!("{} {e}", paint("error:", "31;1"));
                if let Some(hint) = hint(&e) {
                    eprintln!("{} {hint}", paint("hint:", "36"));
                }
            }
            exit_code(&e)
        }
    };
    std::process::exit(code as i32);
}

fn hint(e: &Error) -> Option<&'static str> {
    match e {
        Error::OutputExists(_) => Some("pass --overwrite to replace existing files or --skip-existing to keep them"),
        Error::InvalidParams(_) => Some("see `sigmaray ops describe <op>` for valid params"),
        Error::Unavailable(m) | Error::Provider(m) if m.contains("API key") => Some("manage keys with `sigmaray keys list` / `sigmaray keys set <provider>`"),
        Error::Unavailable(m) if m.contains("model") => Some("install models with `sigmaray models install <id>`"),
        _ => None,
    }
}

pub(crate) fn paint(s: &str, code: &str) -> String {
    if std::io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none() { format!("\x1b[{code}m{s}\x1b[0m") } else { s.to_string() }
}

pub fn print_json(v: &Json) {
    let mut out = std::io::stdout().lock();
    let _ = serde_json::to_writer_pretty(&mut out, v);
    let _ = writeln!(out);
}

fn dispatch(
    engine: &Arc<Engine>,
    ai: &sigmaray_ai::AiServices,
    g: &Global,
    m: &ArgMatches,
    flags: &HashMap<String, opcmd::OpFlags>,
    report: &sigmaray_plugin_host::LoadReport,
) -> Result<()> {
    let (name, sub) = m.subcommand().expect("subcommand required");
    match name {
        "run" => cmd_run(engine, g, sub),
        "batch" => batch::run(engine, g, sub),
        "plugin" => plugin::run(engine, g, report, sub),
        "models" => models::run(ai, g, sub),
        "keys" => keys::run(g, sub),
        "ops" => match sub.subcommand() {
            Some(("list", s)) => {
                let cat = s.get_one::<String>("category");
                let ops: Vec<Json> = engine.list_ops().into_iter().filter(|o| cat.is_none_or(|c| o["category"] == c.as_str())).collect();
                if g.json {
                    print_json(&json!({ "ops": ops }));
                } else {
                    let w = ops.iter().map(|o| o["id"].as_str().unwrap_or("").len()).max().unwrap_or(10);
                    for o in &ops {
                        let aliases: Vec<&str> = o["aliases"].as_array().map(|a| a.iter().filter_map(Json::as_str).collect()).unwrap_or_default();
                        let alias = if aliases.is_empty() { String::new() } else { format!(" ({})", aliases.join(", ")) };
                        println!("{:<w$}  {:<10} {}{}", o["id"].as_str().unwrap_or(""), o["category"].as_str().unwrap_or(""), o["name"].as_str().unwrap_or(""), alias);
                    }
                }
                Ok(())
            }
            Some(("describe", s)) => {
                let d = engine.describe_op(s.get_one::<String>("op").unwrap())?;
                if g.json {
                    print_json(&d);
                } else {
                    print_description(&d);
                }
                Ok(())
            }
            _ => unreachable!(),
        },
        "schema" => {
            match sub.subcommand() {
                Some(("recipe", _)) => print_json(&Recipe::json_schema()),
                Some(("op", s)) => print_json(&engine.registry().resolve(s.get_one::<String>("op").unwrap())?.params_schema()),
                _ => unreachable!(),
            }
            Ok(())
        }
        "manifest" => {
            print_json(&engine.manifest());
            Ok(())
        }
        "openapi" => {
            print_json(&sigmaray_api::openapi(engine));
            Ok(())
        }
        "docs" => {
            let (md, s) = match sub.subcommand() {
                Some(("ops", s)) => (sigmaray_api::ops_markdown(&engine.registry()), s),
                Some(("models", s)) => (ai.manager().catalog().markdown(), s),
                _ => unreachable!(),
            };
            match s.get_one::<String>("out") {
                Some(p) => {
                    std::fs::write(p, md)?;
                    if g.json {
                        print_json(&json!({ "ok": true, "path": p }));
                    }
                }
                None => print!("{md}"),
            }
            Ok(())
        }
        "serve" => {
            let addr: SocketAddr = sub.get_one::<String>("addr").unwrap().parse().map_err(|e| Error::params(format!("--addr: {e}")))?;
            let token = sub.get_one::<String>("token").cloned();
            if !addr.ip().is_loopback() && (!sub.get_flag("allow-remote") || token.is_none()) {
                return Err(Error::params("binding to a non-loopback address requires --allow-remote and --token"));
            }
            if !g.quiet {
                eprintln!("sigmaray API on http://{addr}  (OpenAPI: http://{addr}/openapi.json){}", if token.is_some() { "  [bearer token required]" } else { "" });
            }
            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(sigmaray_api::http::serve(engine.clone(), addr, token))?;
            Ok(())
        }
        "mcp" => {
            sigmaray_api::mcp::serve_stdio(engine.clone())?;
            Ok(())
        }
        "info" => {
            let gpu = engine.gpu_info();
            let services = engine.services();
            let info = json!({
                "version": env!("CARGO_PKG_VERSION"),
                "ops": engine.registry().len(),
                "device": gpu.as_ref().map(|g| json!(g)).unwrap_or(json!("cpu")),
                "execution_provider": services.models().execution_provider(),
                "models_installed": services.models().list_models().iter().filter(|m| m.installed).count(),
            });
            if g.json {
                print_json(&info);
            } else {
                println!("sigmaray {}", env!("CARGO_PKG_VERSION"));
                println!("  ops:     {}", info["ops"]);
                match &gpu {
                    Some(gi) => println!("  device:  {} ({}, {})", gi.name, gi.backend, gi.device_type),
                    None => println!("  device:  CPU"),
                }
                println!("  AI:      {} ({} model(s) installed)", info["execution_provider"].as_str().unwrap_or(""), info["models_installed"]);
            }
            Ok(())
        }
        op => {
            let generator = engine.registry().resolve(op)?;
            let f = flags.get(&generator.descriptor().id).ok_or_else(|| Error::NotFound(op.to_string()))?;
            let req = opcmd::request(generator.as_ref(), f, sub)?;
            let base = RunOptions { base_dir: std::env::current_dir()?, overwrite: g.overwrite, dry_run: sub.get_flag("dry-run"), ..Default::default() };
            let (recipe, opts) = engine.op_job(&req, base)?;
            execute(engine, g, &recipe, &opts)
        }
    }
}

fn cmd_run(engine: &Arc<Engine>, g: &Global, m: &ArgMatches) -> Result<()> {
    let path = PathBuf::from(m.get_one::<String>("recipe").unwrap());
    let mut recipe = Recipe::from_path(&path)?;
    if let Some(inputs) = m.get_many::<String>("input") {
        for kv in inputs {
            let (k, v) = kv.split_once('=').ok_or_else(|| Error::params(format!("--input expects NAME=PATH, got '{kv}'")))?;
            if !recipe.inputs.contains_key(k) {
                return Err(Error::params(format!("recipe has no input '{k}'; inputs: {:?}", recipe.inputs.keys().collect::<Vec<_>>())));
            }
            let abs = std::env::current_dir()?.join(v);
            recipe.inputs.insert(k.to_string(), InputSpec::Path(abs.to_string_lossy().into_owned()));
        }
    }
    apply_sets(engine, &mut recipe, m.get_many::<String>("set"))?;
    let base_dir = path.parent().map(|p| if p.as_os_str().is_empty() { PathBuf::from(".") } else { p.to_path_buf() }).unwrap_or_else(|| PathBuf::from("."));
    let opts =
        RunOptions { base_dir, output_dir: m.get_one::<String>("output-dir").map(PathBuf::from), overwrite: g.overwrite, dry_run: m.get_flag("dry-run"), ..Default::default() };
    execute(engine, g, &recipe, &opts)
}

/// Apply `--set NODE.PARAM=VALUE` overrides, coercing each value with the op's params schema.
pub(crate) fn apply_sets<'a>(engine: &Engine, recipe: &mut Recipe, sets: Option<impl Iterator<Item = &'a String>>) -> Result<()> {
    let Some(sets) = sets else { return Ok(()) };
    let registry = engine.registry();
    for kv in sets {
        let (k, v) = kv.split_once('=').ok_or_else(|| Error::params(format!("--set expects NODE.PARAM=VALUE, got '{kv}'")))?;
        let (node, param) = k.split_once('.').ok_or_else(|| Error::params(format!("--set expects NODE.PARAM=VALUE, got '{kv}'")))?;
        let n = recipe.nodes.iter_mut().find(|n| n.id == node).ok_or_else(|| Error::params(format!("recipe has no node '{node}'")))?;
        let schema = registry.resolve(&n.op)?.params_schema();
        let value = sigmaray_sdk::schema::coerce_cli_value(&schema, param, v)?;
        if !n.params.is_object() {
            n.params = json!({});
        }
        n.params[param] = value;
    }
    Ok(())
}

pub(crate) fn event_sink(g: &Global) -> Option<EventSink> {
    if g.events {
        return Some(Arc::new(|e: Event| {
            let mut err = std::io::stderr().lock();
            let _ = writeln!(err, "{}", serde_json::to_string(&e).unwrap_or_default());
        }));
    }
    if g.json || g.quiet || !std::io::stderr().is_terminal() {
        return None;
    }
    Some(Arc::new(|e: Event| match e {
        Event::NodeStarted { node, op } => eprintln!("{} {node} {}", paint("▸", "36"), paint(&format!("({op})"), "2")),
        Event::NodeFinished { node, cached, duration_ms } => {
            eprintln!("{} {node} {}", paint("✓", "32"), paint(&if cached { "cached".to_string() } else { format!("{duration_ms} ms") }, "2"))
        }
        Event::NodeFailed { node, error, .. } => eprintln!("{} {node}: {error}", paint("✗", "31")),
        _ => {}
    }))
}

fn execute(engine: &Arc<Engine>, g: &Global, recipe: &Recipe, opts: &RunOptions) -> Result<()> {
    if opts.dry_run {
        let plan = engine.plan(recipe)?;
        if g.json {
            print_json(&json!({ "ok": true, "dry_run": true, "plan": plan.to_json(), "recipe": recipe }));
        } else {
            println!("plan for '{}': {} level(s)", recipe.name, plan.levels.len());
            for (i, level) in plan.levels.iter().enumerate() {
                println!("  {}: {}", i + 1, level.join(", "));
            }
            for o in &recipe.outputs {
                println!("  -> {} => {}", o.from, o.path);
            }
        }
        return Ok(());
    }
    let res = engine.run_recipe(recipe, opts, event_sink(g), None)?;
    report(g, &res);
    Ok(())
}

fn report(g: &Global, res: &RunResult) {
    if g.json {
        print_json(&summarize("cli", res));
        return;
    }
    if g.quiet {
        return;
    }
    for w in &res.written {
        let state = if w.skipped { paint("skipped", "33") } else { paint("wrote", "32") };
        println!("{state} {}  {}", w.path, paint(&format!("{}x{} {} {}-bit", w.width, w.height, w.kind, bit_label(w.bit_depth)), "2"));
    }
    if res.written.is_empty() {
        println!("done; no files written");
    }
    eprintln!("{}", paint(&format!("finished in {} ms", res.duration_ms), "2"));
}

fn bit_label(b: sigmaray_core::BitDepth) -> &'static str {
    match b {
        sigmaray_core::BitDepth::U8 => "8",
        sigmaray_core::BitDepth::U16 => "16",
        sigmaray_core::BitDepth::F32 => "32",
    }
}

fn print_description(d: &Json) {
    let s = |k: &str| d[k].as_str().unwrap_or("").to_string();
    println!("{} — {} (v{}, {})", s("id"), s("name"), d["version"], s("category"));
    if !s("description").is_empty() {
        println!("\n{}", s("description"));
    }
    for (title, key) in [("Inputs", "inputs"), ("Outputs", "outputs")] {
        println!("\n{title}:");
        for p in d[key].as_array().into_iter().flatten() {
            let kind = p["kind"].as_str().map(|k| format!(" [{k}]")).unwrap_or_default();
            let req = if p["required"].as_bool() == Some(true) { " (required)" } else { "" };
            println!("  {:<14} {}{kind}{req}", p["name"].as_str().unwrap_or(""), p["type"].as_str().unwrap_or(""));
        }
    }
    if let Some(props) = d["params_schema"]["properties"].as_object() {
        println!("\nParams:");
        for (k, p) in props {
            let def = &d["defaults"][k];
            let desc = p["description"].as_str().unwrap_or("").replace('\n', " ");
            println!("  --{:<18} {:<8} {desc}", k.replace('_', "-"), if def.is_null() { String::new() } else { def.to_string() });
        }
    }
    if let Some(ex) = d["examples"].as_array().filter(|e| !e.is_empty()) {
        println!("\nExamples:");
        for e in ex {
            println!("  # {}\n  {}", e["description"].as_str().unwrap_or(""), e["cli"].as_str().unwrap_or(""));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_documented_example_parses() {
        let registry = builtin_registry();
        let (cmd, _) = cli(&registry);
        for g in registry.list() {
            for ex in &g.descriptor().examples {
                let args: Vec<&str> = ex.cli.split_whitespace().collect();
                assert_eq!(args[0], "sigmaray", "{}: example must start with `sigmaray`", g.descriptor().id);
                if let Err(e) = cmd.clone().try_get_matches_from(&args) {
                    panic!("{}: example `{}` does not parse:\n{e}", g.descriptor().id, ex.cli);
                }
            }
        }
    }
}
