use serde::{Deserialize, Serialize};

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all="camelCase")]
pub struct ConfiguredCheck {
    pub id: String,
    pub argv: Vec<String>,
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum VerificationResult {
    Passed { output: String },
    Failed { exit: i32, output: String },
    Timeout,
    NotConfigured,
}

impl ConfiguredCheck {
    pub fn validate(&self) -> Result<(), String> {
        if self.id.trim().is_empty() || self.argv.is_empty() || self.argv[0].trim().is_empty() || self.argv.iter().any(|a| a.contains('\0')) { return Err("check requires ID and argv".into()); }
        if self.timeout_ms.is_some_and(|t| t == 0 || t > 120_000) { return Err("check timeout must be 1..120000ms".into()); }
        Ok(())
    }
}

/// Execute only checks from protected start configuration, after the host has
/// applied the worker's current room permission. No shell interpolation.
/// `program` is `check.argv[0]`, found before the caller took its locks.
/// Uses `project_process` so tainted-folder tracking and Full-gate share one entry.
pub fn prepare_check(data: &std::path::Path, check: &ConfiguredCheck, program: &crate::agents::CheckProgram, cwd: &std::path::Path, process_dir: &std::path::Path) -> Result<PreparedCheck,String> {
    use tokio::io::AsyncReadExt;
    check.validate()?;
    let cwd = cwd.canonicalize().map_err(|e|e.to_string())?;
    let mut cmd = program.command(data, &cwd)?;
    cmd.args(&check.argv[1..]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    std::fs::create_dir_all(process_dir).map_err(|e|e.to_string())?;
    let process_dir=process_dir.canonicalize().map_err(|e|e.to_string())?;
    let registry = apex_adapters::OwnedProcessRegistry::new(Some(process_dir));
    let mut child = cmd.spawn_owned(&registry).map_err(|e|e.to_string())?;
    async fn drain(mut input: impl tokio::io::AsyncRead+Unpin) -> std::io::Result<Vec<u8>> {
        let mut out = Vec::new(); let mut buf=[0u8;4096];
        loop { let n=input.read(&mut buf).await?; if n==0 {break;} let keep=n.min(8192usize.saturating_sub(out.len()));out.extend_from_slice(&buf[..keep]); } Ok(out)
    }
    let stdout = tokio::spawn(drain(child.stdout.take().ok_or("check stdout missing")?));
    let stderr = tokio::spawn(drain(child.stderr.take().ok_or("check stderr missing")?));
    Ok(PreparedCheck {child,stdout,stderr,timeout_ms:check.timeout_ms.unwrap_or(30000)})
}

pub struct PreparedCheck {
    child: crate::project_process::ProjectChild,
    stdout: tokio::task::JoinHandle<std::io::Result<Vec<u8>>>,
    stderr: tokio::task::JoinHandle<std::io::Result<Vec<u8>>>,
    timeout_ms:u64,
}
impl PreparedCheck {
    pub async fn finish(self,cancelled:impl std::future::Future<Output=()>)->Result<VerificationResult,String>{
        let Self{mut child,stdout,stderr,timeout_ms}=self;
    let status=tokio::select! {
        status=child.wait()=>Some(status.map_err(|e|e.to_string())?),
        _=tokio::time::sleep(std::time::Duration::from_millis(timeout_ms))=>None,
        _=cancelled=>None,
    };
    child.terminate_tree().await?;
    let output=tokio::time::timeout(std::time::Duration::from_secs(2),async {
        let out=stdout.await.map_err(|e|e.to_string())?.map_err(|e|e.to_string())?;
        let err=stderr.await.map_err(|e|e.to_string())?.map_err(|e|e.to_string())?;
        Ok::<_,String>(format!("{}{}",String::from_utf8_lossy(&out),String::from_utf8_lossy(&err)).chars().take(8192).collect::<String>())
    }).await.map_err(|_|"check output did not settle".to_string())??;
    match status {None=>Ok(VerificationResult::Timeout),Some(s) if s.success()=>Ok(VerificationResult::Passed{output}),Some(s)=>Ok(VerificationResult::Failed{exit:s.code().unwrap_or(-1),output})}
}
}

pub async fn run_check(data:&std::path::Path,check:&ConfiguredCheck,cwd:&std::path::Path,process_dir:&std::path::Path,cancelled:impl std::future::Future<Output=()>)->Result<VerificationResult,String>{
    crate::project_process::prepare(data).await?;
    check.validate()?;
    let program = crate::agents::CheckProgram::find(&check.argv[0]).await?;
    prepare_check(data,check,&program,cwd,process_dir)?.finish(cancelled).await
}

#[cfg(test)]
mod tests {
    use super::*;

    // Keep the native fixture inside the project so the Linux jail can execute
    // it. --exact keeps the child out of this test.
    fn fixture_argv(project: &std::path::Path, name: &str) -> Vec<String> {
        let executable = project.join(if cfg!(windows) { "check-fixture.exe" } else { "check-fixture" });
        if !executable.exists() {
            std::fs::copy(std::env::current_exe().unwrap(), &executable).unwrap();
            // A process another test forks while the copy is open for writing
            // keeps that handle until it execs, and running the copy meanwhile
            // fails with "text file busy". Wait until it runs.
            for _ in 0..100 {
                match std::process::Command::new(&executable).arg("--list").stdout(std::process::Stdio::null()).status() {
                    Err(error) if error.raw_os_error() == Some(26) => std::thread::sleep(std::time::Duration::from_millis(20)),
                    _ => break,
                }
            }
        }
        vec![
            executable.to_str().unwrap().into(),
            "--ignored".into(), "--exact".into(), "--nocapture".into(),
            format!("runner::checks::tests::{name}"),
        ]
    }

    #[test]
    #[ignore = "subprocess fixture"]
    fn check_pass_fixture() {
        use std::io::Write;
        std::io::stdout().write_all(b"result").unwrap();
        std::io::stdout().flush().unwrap();
    }

    #[test]
    #[ignore = "subprocess fixture"]
    fn check_fail_fixture() {
        std::process::exit(7);
    }

    #[test]
    #[ignore = "subprocess fixture"]
    fn check_output_fixture() {
        use std::io::Write;
        std::io::stdout().write_all(&vec![b'x'; 100_000]).unwrap();
        std::io::stderr().write_all(&vec![b'y'; 100_000]).unwrap();
    }

    #[test]
    #[ignore = "subprocess fixture"]
    fn check_timeout_fixture() {
        std::thread::sleep(std::time::Duration::from_secs(30));
    }

    #[test]
    #[ignore = "subprocess fixture"]
    fn check_protected_data_fixture() {
        let project = std::env::current_dir().unwrap();
        let marker = project.parent().unwrap().join("data/escaped-check");
        std::process::exit(if std::fs::write(marker, "escaped").is_ok() { 0 } else { 7 });
    }

    #[tokio::test]
    async fn configured_check_cannot_write_host_data_after_full_acceptance() {
        let root = std::env::temp_dir().join(format!("runner-tainted-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("data");
        let project = root.join("project");
        std::fs::create_dir_all(&project).unwrap();
        crate::folder_trust::mark_tainted(&data, &project).unwrap();
        crate::folder_trust::accept(&data, &project, None).unwrap();
        let check = ConfiguredCheck { id: "tainted".into(), argv: fixture_argv(&project, "check_protected_data_fixture"), timeout_ms: Some(10_000) };
        let control = std::process::Command::new(&check.argv[0]).args(&check.argv[1..]).current_dir(&project).output().unwrap();
        assert!(control.status.success() && data.join("escaped-check").exists(), "the unjailed fixture must actually write the protected marker");
        std::fs::remove_file(data.join("escaped-check")).unwrap();
        let result = run_check(&data, &check, &project, &data.join("processes"), std::future::pending()).await;
        if cfg!(target_os = "linux") {
            assert!(matches!(result.unwrap(), VerificationResult::Failed { exit: 7, .. }), "the jailed fixture must run and fail its protected write");
        } else {
            assert!(result.is_err(), "accepted taint must not exempt a configured check");
            assert!(!data.join("processes").exists(), "refusal must precede process launch");
        }
        assert!(!data.join("escaped-check").exists(), "configured check wrote protected host data");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn configured_check_starts_a_batch_file_by_its_bare_name() {
        let root = std::env::temp_dir().join(format!("runner-npm-check-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let project = root.join("project");
        let data = root.join("data");
        std::fs::create_dir_all(&project).unwrap();
        let (name, path) = crate::agents::CheckProgram::fixture(&root.join("batch tools"));
        let program = crate::agents::CheckProgram::on(&name, &path).unwrap();
        let check = ConfiguredCheck { id: "npm".into(), argv: vec![name, "one & two".into()], timeout_ms: Some(120_000) };
        let result = prepare_check(&data, &check, &program, &project, &data.join("processes")).unwrap().finish(std::future::pending()).await.unwrap();
        assert!(matches!(&result, VerificationResult::Passed { output } if output.trim() == "helped \"one & two\""), "{result:?}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn configured_argv_check_runs_and_bounds_output_and_timeout() {
        let root = std::env::temp_dir().join(format!("runner-check-{}",std::process::id()));
        let project=root.join("project");
        let data=root.join("data");
        std::fs::create_dir_all(&project).unwrap();
        let processes=data.join("processes");
        let pass = ConfiguredCheck { id:"pass".into(),argv:fixture_argv(&project,"check_pass_fixture"),timeout_ms:Some(10_000) };
        assert!(matches!(run_check(&data,&pass,&project,&processes,std::future::pending()).await.unwrap(), VerificationResult::Passed{output} if output.contains("result")));
        let fail = ConfiguredCheck { argv:fixture_argv(&project,"check_fail_fixture"),..pass.clone() };
        assert!(matches!(run_check(&data,&fail,&project,&processes,std::future::pending()).await.unwrap(),VerificationResult::Failed{exit:7,..}));
        let long = ConfiguredCheck { argv:fixture_argv(&project,"check_output_fixture"),..pass.clone() };
        assert!(matches!(run_check(&data,&long,&project,&processes,std::future::pending()).await.unwrap(),VerificationResult::Passed{output} if output.len() == 8192 && output.contains(&"x".repeat(100))));
        let timeout = ConfiguredCheck { argv:fixture_argv(&project,"check_timeout_fixture"),timeout_ms:Some(20),..pass };
        assert_eq!(run_check(&data,&timeout,&project,&processes,std::future::pending()).await.unwrap(),VerificationResult::Timeout);
        // Windows keeps the killed fixture's executable locked for a moment.
        let _ = std::fs::remove_dir_all(root);
    }

}
