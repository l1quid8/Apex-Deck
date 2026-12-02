use apex_cli::{
    args::{self, Launch},
    print_mode, runtime,
};

#[tokio::main]
async fn main() {
    apex_cli::authority::harden_process();
    let launch = match args::parse(std::env::args().skip(1)) {
        Ok(launch) => launch,
        Err(error) => {
            eprintln!("apex: {}", apex_cli::input::clean(&error));
            std::process::exit(print_mode::EXIT_USAGE);
        }
    };
    match launch {
        Launch::Help => print!("{}", args::HELP),
        Launch::Version => println!("{}", args::version_line()),
        Launch::Print(args) => {
            let code = print_mode::run(args).await;
            std::process::exit(code);
        }
        Launch::Grants { args, action, options } => {
            if let Err(error) = apex_cli::grants::run(args, action, options).await {
                eprintln!("apex: {}", apex_cli::input::clean(&error));
                std::process::exit(1);
            }
        }
        Launch::Backend { args, stop } => {
            if let Err(error) = apex_cli::backend::lifecycle(&args, stop).await {
                eprintln!("apex: {}", apex_cli::input::clean(&error));
                std::process::exit(1);
            }
        }
        Launch::Interactive(args) => {
            let result = async {
                apex_cli::authority::assert_trusted_startup()?;
                apex_cli::backend::ensure(&args).await?;
                runtime::run(args).await?;
                Ok::<(), String>(())
            }
            .await;
            if let Err(error) = result {
                eprintln!("apex: {}", apex_cli::input::clean(&error));
                std::process::exit(1);
            }
        }
        Launch::Connect { alias, thread } => {
            if let Err(error) = runtime::run_ssh(alias, thread).await {
                eprintln!("apex: {}", apex_cli::input::clean(&error));
                std::process::exit(1);
            }
        }
    }
}
