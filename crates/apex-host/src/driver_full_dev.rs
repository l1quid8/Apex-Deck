// Debug-only standalone Host coordinator for full-access ApexDriver Dev-HMR.
#[cfg(all(
    target_os = "macos",
    debug_assertions,
    feature = "driver-full-dev",
    not(feature = "dev-computer-use")
))]
#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if args.as_slice() == [std::ffi::OsString::from("--check-isolation")] {
        match apex_host::full_dev_check_isolation() {
            Ok(json) => {
                println!("{json}");
                return;
            }
            Err(err) => {
                eprintln!("[Full Dev Host] {err}");
                std::process::exit(1);
            }
        }
    }
    if args.as_slice() == [std::ffi::OsString::from("--init-providers")] {
        match apex_host::full_dev_init_providers() {
            Ok(json) => {
                println!("{json}");
                return;
            }
            Err(err) => {
                eprintln!("[Full Dev Host] {err}");
                std::process::exit(1);
            }
        }
    }
    if args.len() == 2 && args[0] == "--set-key" {
        let name = args[1].to_string_lossy();
        if let Err(err) = apex_host::full_dev_set_key(&name) {
            eprintln!("[Full Dev Host] {err}");
            std::process::exit(1);
        }
        return;
    }
    if args.as_slice() == [std::ffi::OsString::from("--add-agent")] {
        if let Err(err) = apex_host::full_dev_add_agent() {
            eprintln!("[Full Dev Host] {err}");
            std::process::exit(1);
        }
        return;
    }
    if args.as_slice() == [std::ffi::OsString::from("--validate-agent")] {
        match apex_host::full_dev_validate_agent() {
            Ok(json) => {
                println!("{json}");
                return;
            }
            Err(err) => {
                eprintln!("[Full Dev Host] {err}");
                std::process::exit(1);
            }
        }
    }
    if args.as_slice() == [std::ffi::OsString::from("--list-agents")] {
        match apex_host::full_dev_list_agents() {
            Ok(json) => {
                println!("{json}");
                return;
            }
            Err(err) => {
                eprintln!("[Full Dev Host] {err}");
                std::process::exit(1);
            }
        }
    }
    if !args.is_empty() {
        eprintln!("Usage: apexdriver-fulldev [--check-isolation | --init-providers | --set-key <NAME> | --add-agent | --validate-agent | --list-agents]");
        std::process::exit(2);
    }
    if let Err(err) = apex_host::serve_full_dev().await {
        eprintln!("[Full Dev Host] {err}");
        std::process::exit(1);
    }
}

#[cfg(not(all(
    target_os = "macos",
    debug_assertions,
    feature = "driver-full-dev",
    not(feature = "dev-computer-use")
)))]
fn main() {
    std::process::exit(2);
}
