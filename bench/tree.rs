
#[cfg(test)]
mod scratch_bench {
    use super::*;
    #[test]
    #[ignore]
    fn tree_cost() {
        let root = std::path::PathBuf::from("/opt/bench-tree");
        std::fs::create_dir_all(&root).unwrap();
        let mut files = vec![];
        for n in 0..300 {
            let data = vec![n as u8; if n < 3 { 80_000_000 } else { 200_000 }];
            let name = format!("f{n}");
            std::fs::write(root.join(&name), &data).unwrap();
            files.push(PayloadFile { path: name, kind: "file".into(), size: data.len() as u64, mode: 0o644, sha256: format!("{:x}", Sha256::digest(&data)) });
        }
        let manifest = LinuxReleaseManifest { channel: ReleaseChannel::current(), build_number: None, version: "0.9.9".into(), commit: "a".repeat(40), arch: "x64".into(), protocol: 1, evaluation: true, archive_size: 0, archive_sha256: "a".repeat(64), files };
        std::thread::sleep(std::time::Duration::from_secs(3));
        let mut sealed = crate::sealed_files::SealedFiles::default();
        for n in 0..4 {
            let t = std::time::Instant::now();
            validate_tree(&root, &manifest).unwrap();
            let full = t.elapsed();
            let t = std::time::Instant::now();
            protected_path(&root).unwrap();
            sealed.check("m", &root, || validate_tree(&root, &manifest)).unwrap();
            println!("BENCH linux {n}: before {full:?}, after {:?}", t.elapsed());
        }
    }
}
