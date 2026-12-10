//! `sigmaray plugin ...`: manage, scaffold and test plugins.

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use clap::{Arg, ArgAction, ArgMatches, Command};
use serde_json::json;
use sigmaray_api::Engine;
use sigmaray_core::{Error, Result};
use sigmaray_plugin_host::{LoadReport, PluginManager, TemplateKind, cap_str, scaffold};
use sigmaray_sdk::{Capability, Registry, testing};

use crate::{Global, print_json};

pub fn command() -> Command {
    let id = || Arg::new("id").required(true).value_name("PLUGIN");
    Command::new("plugin")
        .about("Install, scaffold and test plugins")
        .subcommand_required(true)
        .subcommand(Command::new("list").about("Installed plugins and their status"))
        .subcommand(Command::new("info").about("Details of one plugin").arg(id()))
        .subcommand(
            Command::new("install")
                .about("Install a plugin folder")
                .arg(Arg::new("path").required(true).value_name("DIR"))
                .arg(Arg::new("project").long("project").action(ArgAction::SetTrue).help("Install into ./.sigmaray/plugins instead of the user folder"))
                .arg(Arg::new("yes").short('y').long("yes").action(ArgAction::SetTrue).help("Approve every requested capability"))
                .arg(Arg::new("approve").long("approve").value_delimiter(',').value_name("CAPS").help("Approve these capabilities (gpu, ai-local, network, filesystem)"))
                .arg(Arg::new("build").long("build").action(ArgAction::SetTrue).help("Run the plugin's build command first")),
        )
        .subcommand(Command::new("remove").about("Uninstall a plugin").arg(id()))
        .subcommand(Command::new("enable").about("Enable a plugin").arg(id()))
        .subcommand(Command::new("disable").about("Disable a plugin").arg(id()))
        .subcommand(
            Command::new("approve")
                .about("Approve capabilities requested by a plugin")
                .arg(id())
                .arg(Arg::new("caps").num_args(0..).value_name("CAP"))
                .arg(Arg::new("all").long("all").action(ArgAction::SetTrue).help("Approve every declared capability")),
        )
        .subcommand(
            Command::new("new")
                .about("Create a plugin from a template")
                .arg(Arg::new("dir").required(true).value_name("DIR"))
                .arg(Arg::new("kind").long("kind").required(true).value_parser(TemplateKind::ALL))
                .arg(Arg::new("id").long("id").value_name("ID").help("Plugin id [default: folder name]"))
                .arg(Arg::new("sdk-path").long("sdk-path").value_name("DIR").help("Use a local sigmaray-sdk checkout (Rust templates)")),
        )
        .subcommand(
            Command::new("test")
                .about("Run the conformance suite on a plugin folder or installed plugin")
                .arg(Arg::new("target").required(true).value_name("DIR|PLUGIN"))
                .arg(Arg::new("size").long("size").default_value("64").value_parser(clap::value_parser!(u32)))
                .arg(Arg::new("bless").long("bless").action(ArgAction::SetTrue).help("(Re)write golden images in <plugin>/tests/golden"))
                .arg(Arg::new("static").long("static").action(ArgAction::SetTrue).help("Only check descriptors and schemas (no runs)")),
        )
}

fn parse_caps(v: Option<clap::parser::ValuesRef<'_, String>>) -> Result<Vec<Capability>> {
    v.into_iter().flatten().map(|c| c.parse::<Capability>().map_err(Error::params)).collect()
}

fn confirm(question: &str) -> bool {
    if !std::io::stdin().is_terminal() {
        return false;
    }
    eprint!("{question} [y/N] ");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).is_ok() && matches!(line.trim(), "y" | "Y" | "yes")
}

pub fn run(engine: &Arc<Engine>, g: &Global, report: &LoadReport, m: &ArgMatches) -> Result<()> {
    let mgr = PluginManager::from_env();
    let (name, sub) = m.subcommand().expect("subcommand required");
    match name {
        "list" => {
            let (plugins, errors) = mgr.discover();
            if g.json {
                print_json(
                    &json!({ "plugins": plugins, "load": report, "invalid": errors.iter().map(|(d, e)| json!({ "dir": d, "error": e.to_string() })).collect::<Vec<_>>(), "user_dir": mgr.user_dir, "project_dir": mgr.project_dir }),
                );
                return Ok(());
            }
            if plugins.is_empty() && report.loaded.is_empty() {
                println!("no plugins installed (folder: {})", mgr.user_dir.display());
            }
            for p in &plugins {
                let status = if !p.enabled {
                    "disabled".to_string()
                } else if !p.pending_approval.is_empty() {
                    format!("needs approval: {}", p.pending_approval.iter().map(|c| cap_str(*c)).collect::<Vec<_>>().join(", "))
                } else if let Some(e) = report.errors.get(&p.id) {
                    format!("error: {e}")
                } else {
                    format!("{} generator(s)", report.loaded.get(&p.id).map(|v| v.len()).unwrap_or(0))
                };
                println!("{:<28} {:<8} {:<12} {status}", p.id, p.version, format!("{:?}", p.kind).to_lowercase());
            }
            for (id, gens) in report.loaded.iter().filter(|(id, _)| !plugins.iter().any(|p| &&p.id == id)) {
                println!("{id:<28} {:<8} {:<12} {} generator(s) (dev)", "", "", gens.len());
            }
            for (d, e) in errors {
                println!("{:<28} invalid: {e}", d.display());
            }
            Ok(())
        }
        "info" => {
            let p = mgr.get(sub.get_one::<String>("id").unwrap())?;
            let gens = report.loaded.get(&p.id).cloned().unwrap_or_default();
            if g.json {
                let mut v = serde_json::to_value(&p)?;
                v["generators"] = json!(gens);
                print_json(&v);
            } else {
                println!("{} {} ({:?}) — {}", p.id, p.version, p.kind, p.name);
                if !p.description.is_empty() {
                    println!("  {}", p.description);
                }
                println!("  folder:       {}", p.dir.display());
                println!("  enabled:      {}", p.enabled);
                println!("  capabilities: {}", p.capabilities.iter().map(|c| cap_str(*c)).collect::<Vec<_>>().join(", "));
                println!("  approved:     {}", p.approved.iter().map(|c| cap_str(*c)).collect::<Vec<_>>().join(", "));
                println!("  generators:   {}", gens.join(", "));
            }
            Ok(())
        }
        "install" => {
            let src = PathBuf::from(sub.get_one::<String>("path").unwrap());
            let manifest = sigmaray_plugin_host::PluginManifest::load(&src)?;
            let requested = manifest.required_capabilities();
            let mut approve = parse_caps(sub.get_many::<String>("approve"))?;
            if sub.get_flag("yes") {
                approve = requested.clone();
            } else if approve.is_empty() && !requested.is_empty() && !g.json {
                let list = requested.iter().map(|c| cap_str(*c)).collect::<Vec<_>>().join(", ");
                if confirm(&format!("Plugin '{}' requests: {list}. Approve?", manifest.plugin.id)) {
                    approve = requested.clone();
                }
            }
            let p = mgr.install(&src, sub.get_flag("project"), &approve, sub.get_flag("build"))?;
            let mut registry = Registry::new();
            let loaded = if p.pending_approval.is_empty() { mgr.load_plugin(&p, &mut registry) } else { Ok(vec![]) };
            if g.json {
                let mut v = serde_json::to_value(&p)?;
                match &loaded {
                    Ok(ids) => v["generators"] = json!(ids),
                    Err(e) => v["load_error"] = json!(e.to_string()),
                }
                print_json(&json!({ "ok": true, "plugin": v }));
            } else {
                println!("installed {} {} into {}", p.id, p.version, p.dir.display());
                match loaded {
                    Ok(ids) if !ids.is_empty() => println!("  generators: {}", ids.join(", ")),
                    Ok(_) => println!("  not loaded until approved: sigmaray plugin approve {} --all", p.id),
                    Err(e) => println!("  warning: failed to load: {e}"),
                }
            }
            Ok(())
        }
        "remove" | "enable" | "disable" => {
            let id = sub.get_one::<String>("id").unwrap();
            match name {
                "remove" => mgr.remove(id)?,
                "enable" => mgr.set_enabled(id, true)?,
                _ => mgr.set_enabled(id, false)?,
            }
            if g.json {
                print_json(&json!({ "ok": true, "plugin": id, "action": name }));
            } else if !g.quiet {
                println!("{name}d {id}");
            }
            Ok(())
        }
        "approve" => {
            let id = sub.get_one::<String>("id").unwrap();
            let caps = if sub.get_flag("all") { mgr.get(id)?.capabilities } else { parse_caps(sub.get_many::<String>("caps"))? };
            if caps.is_empty() {
                return Err(Error::params("name capabilities to approve or pass --all"));
            }
            let p = mgr.approve(id, &caps)?;
            if g.json {
                print_json(&json!({ "ok": true, "plugin": p }));
            } else {
                println!("approved {} for {id}", caps.iter().map(|c| cap_str(*c)).collect::<Vec<_>>().join(", "));
            }
            Ok(())
        }
        "new" => {
            let dir = PathBuf::from(sub.get_one::<String>("dir").unwrap());
            let kind: TemplateKind = sub.get_one::<String>("kind").unwrap().parse().map_err(Error::params)?;
            let default_id = dir.file_name().map(|n| n.to_string_lossy().to_lowercase().replace(' ', "_")).unwrap_or_else(|| "my_plugin".into());
            let id = sub.get_one::<String>("id").cloned().unwrap_or(default_id);
            let sdk = sub.get_one::<String>("sdk-path").map(PathBuf::from);
            let files = scaffold(kind, &id, &dir, sdk.as_deref())?;
            if g.json {
                print_json(&json!({ "ok": true, "id": id, "dir": dir, "files": files }));
            } else {
                println!("created {} plugin '{id}' in {}", sub.get_one::<String>("kind").unwrap(), dir.display());
                for f in files {
                    println!("  {}", f.display());
                }
                println!("next: sigmaray plugin test {}", dir.display());
            }
            Ok(())
        }
        "test" => test(engine, g, &mgr, sub),
        _ => unreachable!(),
    }
}

fn test(engine: &Arc<Engine>, g: &Global, mgr: &PluginManager, m: &ArgMatches) -> Result<()> {
    let target = m.get_one::<String>("target").unwrap();
    let plugin = if Path::new(target).join(sigmaray_plugin_host::PLUGIN_FILE).is_file() { mgr.load_dev(Path::new(target))? } else { mgr.get(target)? };
    let gens = mgr.instantiate(&plugin)?;
    // Built-ins stay available so plugin generators can call them through ctx.call().
    let mut registry = (*engine.registry()).clone();
    for p in &gens {
        registry.unregister(&p.descriptor().id);
    }
    for p in &gens {
        registry.register(p.clone())?;
    }
    if m.get_flag("bless") {
        // SAFETY: single-threaded at this point; the variable is read by the test harness below.
        unsafe { std::env::set_var("SIGMARAY_BLESS", "1") };
    }
    let golden = plugin.dir.join("tests").join("golden");
    let opts = testing::Options {
        size: *m.get_one::<u32>("size").unwrap(),
        golden_dir: (golden.is_dir() || m.get_flag("bless")).then_some(golden),
        registry: Some(Arc::new(registry)),
        context: Some(engine.context_factory()),
        static_only: m.get_flag("static"),
    };
    let reports: Vec<testing::Report> = gens.iter().map(|p| testing::check(p.as_ref(), &opts)).collect();
    let passed = reports.iter().all(|r| r.passed);
    if g.json {
        print_json(&json!({ "ok": passed, "plugin": plugin.id, "reports": reports }));
        if !passed {
            std::process::exit(sigmaray_api::ExitCode::OpFailed as i32);
        }
    } else {
        for r in &reports {
            print!("{}", r.summary());
        }
        println!("{} generator(s), {}", reports.len(), if passed { "all passed" } else { "FAILED" });
    }
    if passed {
        Ok(())
    } else {
        let failed: Vec<&str> = reports.iter().filter(|r| !r.passed).map(|r| r.generator.as_str()).collect();
        Err(Error::other(format!("conformance failed for {}", failed.join(", "))))
    }
}
