use std::{path::Path, sync::Arc};

use serde_json::json;

use super::*;
use crate::Host;

fn assistant() -> PersonalAssistant {
    serde_json::from_value(json!({"id":"a","name":"A","style":"","hostId":"h","profile":null,"allowedFolders":[],"paused":false,"revision":1,"createdAt":0,"counters":{"message":0,"event":0,"task":0,"decision":0},"messages":[],"events":[],"tasks":[]})).unwrap()
}

/// A canonical temp folder, outside the home folder on a normal test machine.
fn temp(name: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!("alfred-projects-{name}-{}-{}", std::process::id(), crate::personal::now()));
    std::fs::create_dir_all(&root).unwrap();
    root.canonicalize().unwrap()
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn binding(host: &str, cwd: &str) -> AssistantProjectBinding {
    AssistantProjectBinding {
        project: ProjectRef { host_id: host.into(), workspace_id: "w".into(), cwd: cwd.into() },
        tools: ProjectTools::Ask,
    }
}

#[test]
fn usable_root_refuses_broad_and_private_folders() {
    let home = Path::new("/home/someone");
    let usable = |path: &str| usable_root(Path::new(path), Some(home));
    for path in ["/", "/home", "/home/someone", "/home/someone/Library"] {
        assert!(!usable(path), "{path}");
    }
    for private in [".ssh", ".aws", ".gnupg", ".kube", "Library/Application Support", "Library/Keychains"] {
        assert!(!usable(&format!("/home/someone/{private}")), "{private}");
        assert!(!usable(&format!("/home/someone/{private}/inner")), "{private}");
    }
    assert!(usable("/home/someone/code/app"));
    assert!(usable("/home/someone/Library/Mobile Documents"));
    assert!(usable("/srv/app"));
    assert!(usable_root(Path::new("/srv/app"), None));
    assert!(!usable_root(Path::new("/"), None));
}

#[test]
fn unassigned_and_foreign_paths_give_no_folder_access() {
    let root = temp("grants");
    let [granted, bound, foreign, unassigned] = ["granted", "bound", "foreign", "unassigned"].map(|name| {
        let path = root.join(name);
        std::fs::create_dir(&path).unwrap();
        text(&path)
    });
    let mut assistant = assistant();
    assert!(tool_folders(&assistant).is_empty());
    assistant.allowed_folders = vec![granted.clone()];
    assistant.projects = vec![binding("h", &bound), binding("other", &foreign)];

    let folders = tool_folders(&assistant);
    assert_eq!(folders, vec![granted]);
    assert!(may_work_in(&assistant, &assistant.projects[0].project).is_err());
    assert!(!folders.contains(&foreign));
    assert!(!folders.contains(&unassigned));
    assert_eq!(bindings_at(&assistant, "h", &bound).len(), 1);
    assert!(bindings_at(&assistant, "h", &foreign).is_empty());
    assert!(bindings_at(&assistant, "h", &unassigned).is_empty());
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn sync_binds_known_local_folders_without_adding_folder_grants() {
    let root = temp("sync");
    let data = root.join("data");
    let project = root.join("project");
    let remote = root.join("remote");
    for path in [&data, &project, &remote] {
        std::fs::create_dir(path).unwrap();
    }
    std::fs::write(data.join("host-id"), "h").unwrap();
    let host: Arc<Host> = Host::new(crate::HostPaths { data, downloads: None }, tokio::runtime::Handle::current());
    host.store()
        .save_session(&json!({"version":1,"workspaces":[
            {"id":"one","path":text(&project)},
            {"id":"two","path":text(&remote),"hostId":"other"}
        ]}))
        .unwrap();

    let mut elsewhere = assistant();
    elsewhere.host_id = "other".into();
    assert!(!host.sync_alfred_projects(&mut elsewhere).unwrap());
    assert!(elsewhere.projects.is_empty());

    let mut assistant = assistant();
    assert!(host.sync_alfred_projects(&mut assistant).unwrap());
    assert_eq!(assistant.projects.len(), 1);
    let bound = &assistant.projects[0];
    assert_eq!(bound.project.host_id, "h");
    assert_eq!(bound.project.workspace_id, "one");
    assert_eq!(bound.project.cwd, text(&project));
    assert!(bound.tools == ProjectTools::Ask);
    assert!(assistant.allowed_folders.is_empty());
    assert!(!host.sync_alfred_projects(&mut assistant).unwrap());

    // A change of access level rebinds the same folder with its new tools.
    assistant.workspace_config_version = Some(4);
    assistant.profile = Some(serde_json::from_value(json!({"id":"alpha","display_name":"Alpha","backend":{"kind":"scripted"}})).unwrap());
    assistant.profile.as_mut().unwrap().access = Access::Full;
    assert!(host.sync_alfred_projects(&mut assistant).unwrap());
    assert!(assistant.projects[0].tools == ProjectTools::Full);
    assert!(assistant.allowed_folders.is_empty());
    // Old clients can send stale per-project levels. Only the current global
    // profile can change the derived bindings on a configured assistant.
    for stale in [ProjectTools::Off, ProjectTools::Ask] {
        assistant.projects[0].tools = stale;
        assert!(host.sync_alfred_projects(&mut assistant).unwrap());
        assert_eq!(assistant.projects[0].tools, ProjectTools::Full);
        assert!(may_work_in(&assistant, &assistant.projects[0].project).is_err());
    }
    assistant.profile.as_mut().unwrap().access = Access::Read;
    assert!(host.sync_alfred_projects(&mut assistant).unwrap());
    assert_eq!(assistant.projects[0].tools, ProjectTools::Ask);
    std::fs::remove_dir_all(root).unwrap();
}
