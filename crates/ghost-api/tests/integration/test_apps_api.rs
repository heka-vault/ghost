//! The apps routes (ADR 0034): what is connected and what each tool may do, the catalog,
//! connecting and disconnecting, and the permissions. No network: connecting is stubbed.

use crate::common;

use std::sync::Arc;

use crate::common::{FakeApps, World, by};
use async_trait::async_trait;
use ghost_core::apps::{AppSpec, ToolInfo, load_apps};
use ghost_core::catalog::{Catalog, CatalogOptions, Fetch, FetchError};
use ghost_core::levels::Autonomy;
use ghost_core::policy::AutonomyPolicy;
use serde_json::{Map, Value, json};

fn linear() -> Value {
    json!({
        "server": {
            "name": "app.linear/linear",
            "title": "Linear",
            "description": "Issues and projects.",
            "version": "1.0.0",
            "remotes": [{"type": "streamable-http", "url": "https://mcp.linear.app/mcp"}],
        }
    })
}

fn github() -> Value {
    json!({
        "server": {
            "name": "io.github.github/github-mcp-server",
            "title": "GitHub",
            "description": "Repos and issues.",
            "version": "2.0.3",
            "remotes": [
                {
                    "type": "streamable-http",
                    "url": "https://api.githubcopilot.com/mcp/",
                    "headers": [{"name": "Authorization", "description": "Token", "isSecret": true}],
                }
            ],
        }
    })
}

/// The registry, faked: `servers` on the first page, none since.
struct FakeFetch(Vec<Value>);

#[async_trait]
impl Fetch for FakeFetch {
    async fn fetch(&self, url: &str) -> Result<Value, FetchError> {
        let servers = if url.contains("updated_since") {
            Vec::new()
        } else {
            self.0.clone()
        };
        Ok(json!({"servers": servers, "metadata": {}}))
    }
}

fn catalog_of(w: &World, name: &str, servers: Vec<Value>) -> Arc<Catalog> {
    Arc::new(Catalog::with_options(
        w.path().join(name),
        CatalogOptions {
            fetch: Some(Arc::new(FakeFetch(servers))),
            ..Default::default()
        },
    ))
}

/// A connected github app by hand, a catalog with two entries, and connecting stubbed: an
/// app that is added just records itself as not connected.
fn with_apps(w: &mut World) -> Arc<FakeApps> {
    let mut spec = AppSpec::runs("github", "x");
    spec.title = "GitHub".into();
    let apps = Arc::new(FakeApps::connected(
        spec,
        vec![
            ToolInfo::new(
                "issue_read",
                "Get an issue. Then do this.",
                Map::new(),
                true,
            ),
            ToolInfo::new("issue_write", "Change an issue.", Map::new(), false),
        ],
    ));
    w.apps = Some(apps.clone());
    w.catalog = Some(catalog_of(w, "catalog.json", vec![linear(), github()]));
    apps
}

fn apps_file(w: &World) -> std::path::PathBuf {
    w.policy_path.parent().unwrap().join("apps.json")
}

#[tokio::test]
async fn apps_list_limits_permissions_status_and_unavailable() {
    // Without an apps subsystem, /apps returns 503 and default policy announces.
    let bare = World::new();
    assert_eq!(bare.client().get("/apps").await.status, 503);
    assert_eq!(
        AutonomyPolicy::default().resolve("x", "y", None),
        Autonomy::Announce
    );

    let mut w = World::new();
    let apps = with_apps(&mut w);
    let c = w.client();
    let listed = c.get("/apps").await;
    let items = listed.json.as_array().unwrap();
    assert_eq!(items.len(), 1);
    let github = &items[0];
    assert_eq!(github["state"], "connected");
    assert_eq!(github["kind"], "local");
    let actions = by(&github["actions"], "name");
    assert_eq!(
        *actions["issue_read"],
        json!({
            "name": "issue_read",
            "description": "Get an issue.",
            "reads": true,
            "level": "allow",
            "rule": "github.issue_read",
            "conditional": false,
        })
    );
    assert_eq!(actions["issue_write"]["level"], "allow"); // open by default
    let r = c
        .put(
            "/permissions",
            json!({"set": {"rule": "github.issue_write", "level": "ask"}}),
        )
        .await;
    assert_eq!(r.status, 200);
    assert!(
        r["ask"]
            .as_array()
            .unwrap()
            .contains(&json!("github.issue_write"))
    );
    c.put("/permissions", json!({"block": ["github.*(repo!=site)"]}))
        .await;
    let view = c.get("/apps/github").await;
    let actions = by(&view["actions"], "name");
    assert_eq!(actions["issue_write"]["level"], "ask");
    assert_eq!(actions["issue_write"]["conditional"], true);
    assert_eq!(
        view["limits"],
        json!({
            "timeout": null, "connect_timeout": null, "result_chars": null, "pinned": [],
            "default_timeout": 300, "default_connect_timeout": 60, "default_result_chars": 24000,
        })
    );
    assert_eq!(c.get("/apps/nope").await.status, 404);

    // Per-app limits and pinned tools round-trip into apps.json, validate bounds, and clear cleanly.
    let r = c
        .put(
            "/apps/github/limits",
            json!({"timeout": 900, "connect_timeout": null, "result_chars": 40000,
                   "pinned": ["issue_read", " issue_read ", ""]}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(r["limits"]["timeout"], 900);
    assert_eq!(r["limits"]["result_chars"], 40000);
    assert_eq!(r["limits"]["pinned"], json!(["issue_read"]));
    let file: Value =
        serde_json::from_str(&std::fs::read_to_string(apps_file(&w)).unwrap()).unwrap();
    let entry = &file["apps"]["github"];
    assert_eq!(entry["timeout"], 900);
    assert_eq!(entry["result_chars"], 40000);
    assert_eq!(entry["pinned"], json!(["issue_read"]));
    assert!(entry.get("connect_timeout").is_none(), "{entry}");
    let r = c
        .put("/apps/github/limits", json!({"timeout": 0, "pinned": []}))
        .await;
    assert_eq!(r.status, 422, "{}", r.text);
    let r = c
        .put(
            "/apps/github/limits",
            json!({"result_chars": 10, "pinned": []}),
        )
        .await;
    assert_eq!(r.status, 422, "{}", r.text);
    assert_eq!(
        c.put("/apps/nope/limits", json!({"pinned": []}))
            .await
            .status,
        404
    );
    let r = c.put("/apps/github/limits", json!({"pinned": []})).await;
    assert_eq!(r.status, 200);
    let file: Value =
        serde_json::from_str(&std::fs::read_to_string(apps_file(&w)).unwrap()).unwrap();
    assert!(file["apps"]["github"].get("timeout").is_none());
    assert!(file["apps"]["github"].get("pinned").is_none());

    // Status and settings surface connected apps and their unset secret placeholders.
    assert_eq!(c.get("/status").await["apps"], json!(["github"]));
    let mut proxy = AppSpec::at("proxy", "http://x");
    proxy.headers.insert("A".into(), "${PROXY_KEY}".into());
    apps.push_spec(proxy);
    let settings = c.get("/settings").await;
    let secrets = by(&settings["secrets"], "name");
    assert_eq!(secrets["PROXY_KEY"]["set"], false);
}

#[tokio::test]
async fn permissions_keep_the_rest_of_the_file_and_refuse_a_bad_rule() {
    let mut w = World::new();
    with_apps(&mut w);
    let c = w.client();
    std::fs::write(
        &w.policy_path,
        "# mine\n\n[routes]\nenabled = [\"digest\"]\n",
    )
    .unwrap();
    let r = c
        .put(
            "/permissions",
            json!({"mode": "read-only", "allow": ["github.issue_write"]}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(r["mode"], "read-only");
    let text = std::fs::read_to_string(&w.policy_path).unwrap();
    assert!(text.starts_with("# mine"));
    assert!(text.contains("enabled = [\"digest\"]"));
    assert_eq!(
        w.gate.autonomy().resolve("github", "issue_write", None),
        Autonomy::Announce
    );
    assert_eq!(
        w.gate.autonomy().resolve("github", "delete_repo", None),
        Autonomy::Deny
    );
    let bad = c
        .put("/permissions", json!({"block": ["github.(oops"]}))
        .await;
    assert_eq!(bad.status, 422);
    assert!(bad.detail().contains("is not a rule"));
    assert_eq!(
        c.get("/permissions").await["allow"],
        json!(["github.issue_write"])
    );
    let view = c.get("/policy").await;
    assert_eq!(view["permissions"]["mode"], "read-only");
}

#[tokio::test]
async fn catalog_lists_first_party_apps_searches_and_groups_publishers() {
    let mut w = World::new();
    with_apps(&mut w);
    let c = w.client();
    let page = c.get("/catalog").await;
    // the registry's first-party apps, then Ghost's own list of the ones it lacks (ADR 0076)
    assert_eq!(
        common::strings(&page["entries"], "title"),
        vec![
            "GitHub",
            "Linear",
            "Gmail",
            "Google Calendar",
            "Google Drive",
            "Slack"
        ]
    );
    assert_eq!(page["entries"][0]["listed_by_ghost"], false);
    let gmail = c.get("/catalog/ghost/gmail").await;
    assert_eq!(gmail["listed_by_ghost"], true);
    assert_eq!(gmail["options"][0]["kind"], "sign_in");
    assert!(gmail["publisher"].is_null());
    let gh = &page["entries"][0];
    assert_eq!(gh["suggested_name"], "github-2"); // github is taken
    // Ghost is registered with GitHub (ADR 0076): the sign-in leads, the token is the other way
    assert_eq!(gh["options"][0]["kind"], "sign_in");
    assert_eq!(gh["options"][0]["id"], "remote-0-sign-in");
    assert_eq!(gh["options"][1]["kind"], "key");
    assert_eq!(gh["options"][1]["settings"][0]["secret"], true);
    assert_eq!(c.get("/catalog?search=projects").await["total"], 1);
    let entry = c.get("/catalog/app.linear/linear").await;
    assert_eq!(entry["options"][0]["label"], "Sign in");

    // #37: PostHog results fold under PostHog's own; publisher/host metadata stays intact.
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ghost-core/tests/fixtures/catalog_posthog.json");
    let six: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(fixture).unwrap()).unwrap();
    let mut w2 = World::new();
    with_apps(&mut w2);
    w2.catalog = Some(catalog_of(&w2, "catalog3.json", six));
    let c2 = w2.client();
    c2.get("/catalog").await;
    let page = c2.get("/catalog?search=posthog").await;
    assert_eq!(page["total"], 2);
    assert_eq!(page["entries"].as_array().unwrap().len(), 2);
    let own = &page["entries"][0];
    let engageable = &page["entries"][1];
    assert_eq!(own["name"], "io.github.PostHog/mcp");
    assert_eq!(
        own["publisher"],
        json!({"name": "PostHog", "verified": "github"})
    );
    assert_eq!(
        own["maker"],
        json!({"product": "PostHog", "evidence": ["publisher", "remote"]})
    );
    assert_eq!(own["product"], "PostHog");
    assert_eq!(own["product_maker"], Value::Null);
    assert!(
        own["updated_at"]
            .as_str()
            .unwrap()
            .starts_with("2026-01-07T16:34:40")
    );
    assert_eq!(own["options"][0]["host"], "mcp.posthog.com");
    assert_eq!(own["options"][0]["host_owner"], "maker");
    let others = by(&own["others"], "name");
    assert_eq!(others.len(), 4);
    assert!(others.values().all(|o| o["others"] == json!([])));
    let gateway = others["io.github.pipeworx-io/posthog"];
    assert_eq!(gateway["maker"], Value::Null);
    assert_eq!(gateway["product"], "PostHog");
    assert_eq!(gateway["product_maker"], "io.github.PostHog/mcp");
    assert_eq!(gateway["options"][0]["host"], "gateway.pipeworx.io");
    assert_eq!(gateway["options"][0]["host_owner"], "publisher");
    let armory = others["com.mcparmory/posthog"];
    assert_eq!(
        armory["publisher"],
        json!({"name": "mcparmory.com", "verified": "domain"})
    );
    let shape: Vec<(Value, Value, Value)> = armory["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| {
            (
                o["registry"].clone(),
                o["package"].clone(),
                o["host"].clone(),
            )
        })
        .collect();
    assert_eq!(
        shape,
        vec![
            (json!("pypi"), json!("mcparmory-posthog"), Value::Null),
            (
                json!("oci"),
                json!("ghcr.io/mcparmory/posthog:1.0.5"),
                Value::Null
            ),
        ]
    );
    assert_eq!(engageable["product"], Value::Null);
    assert_eq!(engageable["others"], json!([]));
    let one = c2.get("/catalog/io.github.pipeworx-io/posthog").await;
    assert_eq!(one["product"], "PostHog");
    assert_eq!(one["others"], json!([]));
}

fn skills_entry() -> Value {
    json!({
        "server": {
            "name": "io.github.someone/skills",
            "title": "Skills",
            "version": "1",
            "remotes": [{"type": "streamable-http", "url": "https://skills.example/mcp"}],
        }
    })
}

#[tokio::test]
async fn connecting_from_catalog_keeps_secrets_in_vault_and_blocks_reserved_or_colliding_names() {
    let mut w = World::new();
    let apps = with_apps(&mut w);
    let c = w.client();
    c.get("/catalog").await;
    let r = c
        .post(
            "/apps",
            Some(json!({
                "catalog": "io.github.github/github-mcp-server",
                "option": "remote-0",
                "name": "work-github",
                "values": {"Authorization": "ghp_secret_value"},
            })),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert!(!r.text.contains("ghp_secret_value"));
    let app = &r["apps"][0];
    assert_eq!(app["name"], "work-github");
    assert_eq!(app["kind"], "key");
    assert_eq!(app["state"], "failed");
    assert_eq!(
        app["settings"],
        json!(["GHOST_APP_WORK_GITHUB_AUTHORIZATION"])
    );
    let saved = load_apps(&apps_file(&w));
    let saved = saved.get("work-github").unwrap();
    assert_eq!(
        saved.headers.get("Authorization").unwrap(),
        "${GHOST_APP_WORK_GITHUB_AUTHORIZATION}"
    );
    // Into the vault (ADR 0036), sealed; no plaintext file holds it.
    assert_eq!(
        w.vault
            .value("GHOST_APP_WORK_GITHUB_AUTHORIZATION")
            .unwrap()
            .as_str(),
        "Bearer ghp_secret_value"
    );
    let raw = std::fs::read(w.vault.path()).unwrap();
    assert!(!raw.windows(10).any(|win| win == b"ghp_secret"));
    assert!(!w.env_path.parent().unwrap().join("apps.env").exists());
    assert!(!w.env_path.exists());
    assert_eq!(
        apps.started()
            .iter()
            .map(|s| s.name.clone())
            .collect::<Vec<_>>(),
        vec!["work-github".to_string()]
    );
    let again = c
        .post(
            "/apps",
            Some(json!({
                "catalog": "io.github.github/github-mcp-server",
                "option": "remote-0",
                "name": "work-github",
                "values": {"Authorization": "x"},
            })),
        )
        .await;
    assert_eq!(again.status, 409);
    let missing = c
        .post(
            "/apps",
            Some(json!({"catalog": "io.github.github/github-mcp-server", "option": "remote-0"})),
        )
        .await;
    assert_eq!(missing.status, 422);
    assert!(missing.detail().contains("needed"));

    // Two apps whose sanitized env key names collide (`my-app` vs `my_app`) conflict with 409.
    let url = "https://mcp.example.com/mcp";
    assert_eq!(
        c.post(
            "/apps",
            Some(json!({"url": url, "name": "my-app", "values": {"key": "k1"}})),
        )
        .await
        .status,
        200
    );
    let clash = c
        .post(
            "/apps",
            Some(json!({"url": url, "name": "my_app", "values": {"key": "k2"}})),
        )
        .await;
    assert_eq!(clash.status, 409);
    assert!(clash.detail().contains("my-app"));
    assert_eq!(
        w.vault.value("GHOST_APP_MY_APP_KEY").unwrap().as_str(),
        "Bearer k1"
    );
    assert!(!apps.has_spec("my_app"));

    // Reserved Ghost names cannot be taken by a catalog app, URL, or pasted config.
    let mut w2 = World::new();
    let apps2 = with_apps(&mut w2);
    w2.catalog = Some(catalog_of(&w2, "catalog2.json", vec![skills_entry()]));
    let c2 = w2.client();
    c2.get("/catalog").await;
    let entry = c2.get("/catalog/io.github.someone/skills").await;
    assert_eq!(entry["suggested_name"], "skills-app");
    let r = c2
        .post(
            "/apps",
            Some(json!({"catalog": "io.github.someone/skills", "option": "remote-0"})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(r["apps"][0]["name"], "skills-app");
    for name in ["skills", "conversations", "waiting"] {
        let r = c2
            .post(
                "/apps",
                Some(json!({"url": "https://x.example/mcp", "name": name})),
            )
            .await;
        assert_eq!(r.status, 422, "{name}");
        assert!(r.detail().contains("Ghost's own"));
        assert!(!apps2.has_spec(name));
    }
    let pasted = json!({"mcpServers": {"outputs": {"url": "https://x.example/mcp"}}}).to_string();
    let r = c2.post("/apps", Some(json!({"config": pasted}))).await;
    assert_eq!(r.status, 422);
    assert!(r.detail().contains("Ghost's own"));
}

#[tokio::test]
async fn connecting_from_pasted_config_or_url_moves_secrets_and_validates_entries() {
    let mut w = World::new();
    let apps = with_apps(&mut w);
    let c = w.client();

    // Invalid entry in pasted config refuses the whole batch without starting any app.
    let bad_batch = json!({
        "mcpServers": {
            "good": {"url": "https://good.example/mcp"},
            "Bad Name": {"url": "https://bad.example/mcp"},
        }
    })
    .to_string();
    let r = c.post("/apps", Some(json!({"config": bad_batch}))).await;
    assert_eq!(r.status, 422);
    assert!(r.detail().contains("Bad Name"));
    assert!(apps.started().is_empty());
    assert!(!apps.has_spec("good"));

    // Unknown fields are reported in `problems`.
    let noted =
        json!({"mcpServers": {"good": {"url": "https://good.example/mcp", "x": 1}}}).to_string();
    let r = c.post("/apps", Some(json!({"config": noted}))).await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert!(
        r["problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p.as_str().unwrap().contains('x'))
    );

    // Pasted headers, CLI arguments, and query-string keys are moved to the vault; 0600 file.
    let pasted = json!({
        "mcpServers": {
            "mobbin": {
                "type": "http",
                "url": "http://proxy/mcp",
                "headers": {"Authorization": format!("Bearer {}", "k".repeat(40))},
            },
            "brave": {"command": "npx", "args": ["-y", "brave-search", "--api-key", "BSAx1"]},
            "maps": {"url": "https://maps.example/mcp?key=AIzaSy123&lang=en"},
        }
    })
    .to_string();
    let r = c.post("/apps", Some(json!({"config": pasted}))).await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert!(!r.text.contains(&"k".repeat(40)));
    assert!(!r.text.contains("BSAx1") && !r.text.contains("AIzaSy123"));
    assert_eq!(r["problems"], json!([]));
    let path = apps_file(&w);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("BSAx1") && !text.contains("AIzaSy123"));
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let saved = load_apps(&path);
    assert_eq!(
        saved
            .get("mobbin")
            .unwrap()
            .headers
            .get("Authorization")
            .unwrap(),
        "${GHOST_APP_MOBBIN_AUTHORIZATION}"
    );
    assert_eq!(
        saved.get("brave").unwrap().args.last().unwrap(),
        "${GHOST_APP_BRAVE_API_KEY}"
    );
    assert_eq!(
        saved.get("maps").unwrap().url.as_deref().unwrap(),
        "https://maps.example/mcp?key=${GHOST_APP_MAPS_KEY}&lang=en"
    );
    assert_eq!(
        w.vault.value("GHOST_APP_BRAVE_API_KEY").unwrap().as_str(),
        "BSAx1"
    );
    assert_eq!(
        w.vault.value("GHOST_APP_MAPS_KEY").unwrap().as_str(),
        "AIzaSy123"
    );
    let view = c.get("/apps/maps").await;
    assert_eq!(view["settings"], json!(["GHOST_APP_MAPS_KEY"]));
    assert_eq!(view["kind"], "key");

    // Another tool's `client_id` in a pasted config is ignored (ADR 0068).
    let with_client = json!({"apps": {"slack": {
        "url": "https://mcp.slack.com/mcp", "sign_in": true,
        "client_id": "another-products-client"
    }}})
    .to_string();
    let r = c.post("/apps", Some(json!({"config": with_client}))).await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(load_apps(&path).get("slack").unwrap().client_id, None);

    // Direct URL connect and invalid URL / empty body refusals.
    let r = c
        .post(
            "/apps",
            Some(json!({"url": "https://mcp.notion.com/mcp", "name": "notion"})),
        )
        .await;
    assert_eq!(r.status, 200);
    assert_eq!(r["apps"][0]["kind"], "sign_in");
    assert_eq!(
        c.post("/apps", Some(json!({"url": "ftp://x"})))
            .await
            .status,
        422
    );
    assert_eq!(c.post("/apps", Some(json!({}))).await.status, 422);
}

#[tokio::test]
async fn disconnecting_removes_only_that_apps_entry_and_keys() {
    let mut w = World::new();
    let apps = with_apps(&mut w);
    let c = w.client();
    c.post(
        "/apps",
        Some(json!({"url": "https://mcp.notion.com/mcp", "name": "notion"})),
    )
    .await;
    assert!(load_apps(&apps_file(&w)).get("notion").is_some());
    for (name, key) in [("work", "k1"), ("work-2", "k2")] {
        let r = c
            .post(
                "/apps",
                Some(json!({"url": "https://mcp.example.com/mcp", "name": name, "values": {"key": key}})),
            )
            .await;
        assert_eq!(r.status, 200, "{}", r.text);
    }
    w.vault
        .set("GHOST_APP_WORK_MINE", "kept-by-the-operator")
        .unwrap();
    assert_eq!(c.delete("/apps/work").await["ok"], true);
    let left = w.vault.names();
    assert!(!left.contains(&"GHOST_APP_WORK_KEY".to_string()));
    assert!(left.contains(&"GHOST_APP_WORK_2_KEY".to_string())); // sibling app's key stays
    assert!(left.contains(&"GHOST_APP_WORK_MINE".to_string())); // operator's own key stays

    assert_eq!(c.delete("/apps/notion").await["ok"], true);
    assert!(load_apps(&apps_file(&w)).get("notion").is_none());
    assert!(!apps.has_spec("notion"));
    assert_eq!(c.delete("/apps/notion").await.status, 404);
}

#[tokio::test]
async fn locked_keyring_and_refused_keys_leave_nothing_half_changed() {
    // Refused vault values never echo and leave apps.json and vault untouched.
    let mut w = World::new();
    let apps = with_apps(&mut w);
    let c = w.client();
    for bad in ["k".repeat(16_001), "two\nlines-0123456789".to_string()] {
        let r = c
            .post(
                "/apps",
                Some(json!({"url": "https://mcp.example.com/mcp", "name": "example", "values": {"key": bad}})),
            )
            .await;
        assert_eq!(r.status, 422);
        assert!(!r.text.contains(&bad));
        assert!(load_apps(&apps_file(&w)).get("example").is_none());
        assert!(w.vault.names().is_empty());
    }
    assert!(apps.started().is_empty());

    // Connecting and disconnecting a password-bearing app both refuse with 423 while locked.
    let r = c
        .post(
            "/apps",
            Some(json!({"url": "https://mcp.example.com/mcp", "name": "work", "values": {"key": "k1"}})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text);
    w.keyring.set_locked(true);
    assert!(!w.vault.open());
    let add_locked = c
        .post(
            "/apps",
            Some(json!({"url": "https://mcp.example.com/mcp", "name": "example", "values": {"key": "k2"}})),
        )
        .await;
    assert_eq!(add_locked.status, 423);
    assert!(add_locked.detail().contains("keyring"));
    assert!(load_apps(&apps_file(&w)).get("example").is_none());

    let del_locked = c.delete("/apps/work").await;
    assert_eq!(del_locked.status, 423);
    assert!(del_locked.detail().contains("locked"));
    assert!(apps.has_spec("work"));

    w.keyring.set_locked(false);
    assert!(w.vault.open());
    assert_eq!(c.delete("/apps/work").await.status, 200);
    assert!(!w.vault.names().contains(&"GHOST_APP_WORK_KEY".to_string()));
    // An app with no passwords of Ghost's disconnects whatever the keyring says.
    w.keyring.set_locked(true);
    assert!(!w.vault.open());
    assert_eq!(c.delete("/apps/github").await.status, 200);
}

#[tokio::test]
async fn apps_json_preserves_unreadable_entries_and_refuses_corrupt_json() {
    // Unreadable entries and extra top-level keys stay verbatim across add and delete.
    let mut w = World::new();
    with_apps(&mut w);
    let c = w.client();
    let path = apps_file(&w);
    let theirs = json!({
        "Bad Name": {"url": "https://bad.example/mcp"},
        "later": {"command": "later-app", "disabled": true},
        "both": {"url": "https://x", "command": "y"},
    });
    std::fs::write(&path, json!({"apps": theirs, "note": "mine"}).to_string()).unwrap();
    let url = "https://mcp.notion.com/mcp";
    assert_eq!(
        c.post("/apps", Some(json!({"url": url, "name": "notion"})))
            .await
            .status,
        200
    );
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(raw["note"], "mine");
    let mut others = raw["apps"].as_object().unwrap().clone();
    others.remove("notion");
    assert_eq!(Value::Object(others), theirs);
    assert_eq!(raw["apps"]["notion"]["url"], url);
    assert_eq!(c.delete("/apps/notion").await.status, 200);
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(raw, json!({"apps": theirs, "note": "mine"}));

    // Corrupt JSON is never overwritten by connect or disconnect.
    let mut w2 = World::new();
    let apps2 = with_apps(&mut w2);
    let c2 = w2.client();
    let path2 = apps_file(&w2);
    let broken = "{\"apps\": {\"github\": {\"command\": \"github-mcp-server\",}}";
    std::fs::write(&path2, broken).unwrap();
    let r = c2
        .post(
            "/apps",
            Some(json!({"url": "https://mcp.notion.com/mcp", "name": "notion"})),
        )
        .await;
    assert_eq!(r.status, 409);
    assert!(r.detail().contains("apps.json"));
    assert_eq!(std::fs::read_to_string(&path2).unwrap(), broken);
    assert!(apps2.started().is_empty());
    assert!(!apps2.has_spec("notion"));
    let r = c2.delete("/apps/github").await;
    assert_eq!(r.status, 409);
    assert_eq!(std::fs::read_to_string(&path2).unwrap(), broken);
    assert!(apps2.has_spec("github"));
}

const CLIENT_SECRET: &str = "GOCSPX-own-client-secret-value";

#[tokio::test]
async fn sign_in_client_lifecycle_issuer_binding_and_replace_cleanup() {
    // ADR 0076: client ID + vault-stored secret bound to the app's issuer, never leaked.
    let mut w = World::new();
    with_apps(&mut w);
    w.signins = Some(Arc::new(common::FakeSignIns::new()));
    let c = w.client();
    c.get("/catalog").await;
    let r = c
        .post(
            "/apps",
            Some(json!({
                "catalog": "ghost/gmail",
                "option": "remote-0",
                "client_id": "123-abc.apps.googleusercontent.com",
                "client_secret": CLIENT_SECRET,
            })),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert!(!r.text.contains(CLIENT_SECRET));
    let app = &r["apps"][0];
    assert_eq!(app["kind"], "sign_in");
    let client = &app["sign_in_client"];
    assert_eq!(client["client_id"], "123-abc.apps.googleusercontent.com");
    assert_eq!(client["has_secret"], true);
    assert_eq!(client["service"], "Google");
    assert_eq!(client["secret"], "required");
    assert_eq!(
        client["make_a_client"],
        "https://console.cloud.google.com/auth/clients"
    );
    let saved = load_apps(&apps_file(&w));
    let gmail = saved.get("gmail").unwrap();
    assert_eq!(
        gmail.client_secret.as_deref(),
        Some("${GHOST_APP_GMAIL_CLIENT_SECRET}")
    );
    assert_eq!(
        gmail.client_issuer.as_deref(),
        Some("https://accounts.google.com")
    );
    let file = std::fs::read_to_string(apps_file(&w)).unwrap();
    assert!(!file.contains(CLIENT_SECRET), "{file}");
    assert_eq!(
        w.vault
            .value("GHOST_APP_GMAIL_CLIENT_SECRET")
            .unwrap()
            .as_str(),
        CLIENT_SECRET
    );
    for path in ["/apps", "/apps/gmail", "/passwords", "/audit"] {
        let r = c.get(path).await;
        assert!(!r.text.contains(CLIENT_SECRET), "{path}: {}", r.text);
    }

    // Updating client_id without client_secret keeps the existing secret.
    let r = c
        .put(
            "/apps/gmail/sign-in-client",
            json!({"client_id": "456-def.apps.googleusercontent.com"}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(r["apps"][0]["sign_in_client"]["has_secret"], true);
    assert_eq!(
        w.vault
            .value("GHOST_APP_GMAIL_CLIENT_SECRET")
            .unwrap()
            .as_str(),
        CLIENT_SECRET
    );
    let saved = load_apps(&apps_file(&w));
    assert_eq!(
        saved.get("gmail").unwrap().client_id.as_deref(),
        Some("456-def.apps.googleusercontent.com")
    );
    assert_eq!(
        saved.get("gmail").unwrap().client_secret.as_deref(),
        Some("${GHOST_APP_GMAIL_CLIENT_SECRET}")
    );

    // Replacing an app without client fields drops its old client_id and vault secret.
    let r = c
        .post(
            "/apps",
            Some(json!({"catalog": "ghost/gmail", "option": "remote-0", "name": "gmail", "replace": true})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(
        load_apps(&apps_file(&w)).get("gmail").unwrap().client_id,
        None
    );
    assert!(w.vault.value("GHOST_APP_GMAIL_CLIENT_SECRET").is_none());

    // Setting, explicitly forgetting, clearing, and validating sign-in client fields.
    assert_eq!(
        c.put(
            "/apps/gmail/sign-in-client",
            json!({"client_id": "456-def.apps.googleusercontent.com", "client_secret": CLIENT_SECRET}),
        )
        .await
        .status,
        200
    );
    let r = c
        .put(
            "/apps/gmail/sign-in-client",
            json!({"client_id": "456-def.apps.googleusercontent.com", "forget_secret": true}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(r["apps"][0]["sign_in_client"]["has_secret"], false);
    assert!(w.vault.value("GHOST_APP_GMAIL_CLIENT_SECRET").is_none());
    assert_eq!(
        c.put(
            "/apps/gmail/sign-in-client",
            json!({"client_id": "x", "client_secret": "y-secret-value", "forget_secret": true}),
        )
        .await
        .status,
        422
    );
    let r = c
        .put("/apps/gmail/sign-in-client", json!({"client_id": null}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert!(r["apps"][0]["sign_in_client"]["client_id"].is_null());
    for (path, body) in [
        ("/apps/gmail/sign-in-client", json!({"client_secret": "x"})),
        (
            "/apps/gmail/sign-in-client",
            json!({"client_id": "has space"}),
        ),
        ("/apps/github/sign-in-client", json!({"client_id": "abc"})),
    ] {
        let r = c.put(path, body).await;
        assert_eq!(r.status, 422, "{path}: {}", r.text);
    }
    assert_eq!(
        c.put("/apps/nope/sign-in-client", json!({"client_id": "a"}))
            .await
            .status,
        404
    );

    // An app that advertises no issuer refuses a client and writes nothing.
    let mut w2 = World::new();
    with_apps(&mut w2);
    let signins = Arc::new(common::FakeSignIns::new());
    *signins.issuer.lock().unwrap() = None;
    w2.signins = Some(signins);
    let c2 = w2.client();
    c2.get("/catalog").await;
    let r = c2
        .post(
            "/apps",
            Some(json!({"catalog": "ghost/gmail", "option": "remote-0",
                        "client_id": "abc", "client_secret": "s3cret-value-123"})),
        )
        .await;
    assert_eq!(r.status, 422, "{}", r.text);
    assert!(
        r.detail().contains("doesn't say where it signs in"),
        "{}",
        r.text
    );
    assert!(load_apps(&apps_file(&w2)).get("gmail").is_none());
    assert!(w2.vault.value("GHOST_APP_GMAIL_CLIENT_SECRET").is_none());
}
