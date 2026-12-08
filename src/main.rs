// SPDX-License-Identifier: GPL-3.0-or-later
//! sigmaos-system-admin — account database audit CLI.

use sigmaos_system_admin as lib;
use std::process::ExitCode;

fn usage() -> ! {
    eprintln!("usage: sigmaos-system-admin <cmd> [args]");
    eprintln!("  audit                  run pwck-style audit on live databases");
    eprintln!("  users                  list passwd entries (name uid gid shell)");
    eprintln!("  groups                 list group entries with members");
    eprintln!("  shadow <user>          show shadow status for a user");
    std::process::exit(2);
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        usage();
    }
    match args[0].as_str() {
        "audit" => match lib::load_live() {
            Ok((pw, gr, sh)) => {
                let findings = lib::audit(&pw, &gr, &sh);
                for f in &findings {
                    println!(
                        "{:<5} {:<24} {:<28} {}",
                        f.severity.label(),
                        f.rule,
                        f.subject,
                        f.detail
                    );
                }
                let errs = findings
                    .iter()
                    .filter(|f| f.severity == lib::Severity::Error)
                    .count();
                eprintln!(
                    "{} passwd, {} groups, {} shadow entries — {} findings ({} errors)",
                    pw.len(),
                    gr.len(),
                    sh.len(),
                    findings.len(),
                    errs
                );
                if errs > 0 {
                    ExitCode::FAILURE
                } else {
                    ExitCode::SUCCESS
                }
            }
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        "users" => match std::fs::read_to_string(lib::passwd_path()) {
            Ok(t) => match lib::parse_passwd(&t) {
                Ok(v) => {
                    for p in &v {
                        println!("{:<20} {:>6} {:>6}  {}", p.name, p.uid, p.gid, p.shell);
                    }
                    eprintln!("{} users", v.len());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("parse error: {e}");
                    ExitCode::FAILURE
                }
            },
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        "groups" => match std::fs::read_to_string(lib::group_path()) {
            Ok(t) => match lib::parse_group(&t) {
                Ok(v) => {
                    for g in &v {
                        println!(
                            "{:<20} {:>6}  {}",
                            g.name,
                            g.gid,
                            if g.members.is_empty() {
                                "-".to_string()
                            } else {
                                g.members.join(",")
                            }
                        );
                    }
                    eprintln!("{} groups", v.len());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("parse error: {e}");
                    ExitCode::FAILURE
                }
            },
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        "shadow" if args.len() == 2 => {
            let t = match std::fs::read_to_string(lib::shadow_path()) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("error: {e} (shadow requires root)");
                    return ExitCode::FAILURE;
                }
            };
            let m = lib::parse_shadow(&t);
            match m.get(&args[1]) {
                Some(s) => {
                    println!("{}", s.label());
                    ExitCode::SUCCESS
                }
                None => {
                    eprintln!("no shadow entry for {}", args[1]);
                    ExitCode::FAILURE
                }
            }
        }
        _ => usage(),
    }
}
