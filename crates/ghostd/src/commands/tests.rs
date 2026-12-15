//! The router over the real transport and a fake `t3` in memory. Every message, title and
//! answer here is synthetic; nothing runs the real `t3`.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::t3::{CliConfig, CliOutput, CliRequest, LinkStore, T3Cli, T3Error, T3Transport};

// --- The fake program ------------------------------------------------------------------------

#[derive(Clone)]
struct Thread {
    project: String,
    title: String,
    status: String,
    runs: u64,
    items: u64,
    latest: Option<String>,
    active: Option<String>,
    pending: Vec<String>,
    /// Structured question words, as a newer T3 might report them. v0.1.16 reports none.
    prompt: Option<(String, Vec<String>)>,
    messages: Vec<(String, Option<String>, String)>,
    read_only: bool,
    archived: bool,
    stamp: u64,
}

fn thread(project: &str, title: &str) -> Thread {
    Thread {
        project: project.into(),
        title: title.into(),
        status: "completed".into(),
        runs: 1,
        items: 2,
        latest: Some("run-1".into()),
        active: None,
        pending: Vec::new(),
        prompt: None,
        messages: vec![(
            "assistant".into(),
            Some("run-1".into()),
            "Earlier reply.".into(),
        )],
        read_only: false,
        archived: false,
        stamp: 0,
    }
}

/// What the next `thread send` does.
enum Script {
    Reply(&'static str),
    Ask {
        request: &'static str,
        prompt: Option<(&'static str, Vec<&'static str>)>,
        context: &'static str,
    },
    Fail,
    /// Accepted, still running when the router stops waiting.
    Busy,
    /// Times out without T3 Code taking it.
    TimeoutLost,
    /// Times out after T3 Code took it and replied.
    TimeoutAccepted,
    /// A question appears just before the send, so the send answers it.
    QuestionAppears(&'static str),
    /// The pending question is answered elsewhere just before the send.
    AnsweredElsewhere,
}

#[derive(Default)]
struct World {
    /// `None`: `t3 project list` doesn't exist (v0.1.16).
    projects: Option<Vec<(String, String)>>,
    /// `--project` selector (a folder or an ID) to thread IDs.
    selectors: HashMap<String, Vec<String>>,
    threads: BTreeMap<String, Thread>,
    scripts: VecDeque<Script>,
    shows: Vec<String>,
    sends: Vec<(String, String)>,
    /// One-shot hook invoked during `thread show` (simulates Settings API writing or clearing
    /// `t3-link.json` while preflight awaits `thread show`).
    on_show: Option<Box<dyn FnOnce() + Send>>,
    down: bool,
}

struct Fake(Arc<Mutex<World>>);

#[async_trait]
impl T3Cli for Fake {
    async fn run(&self, _config: &CliConfig, request: CliRequest) -> Result<CliOutput, T3Error> {
        let stdin = request.stdin.as_ref().map(|s| s.to_string());
        self.0.lock().unwrap().run(&request.args, stdin)
    }
}

fn ok(stdout: String) -> Result<CliOutput, T3Error> {
    Ok(CliOutput {
        exit_code: Some(0),
        stdout: stdout.into_bytes(),
        stderr: Vec::new(),
    })
}

fn fail(stderr: &str) -> Result<CliOutput, T3Error> {
    Ok(CliOutput {
        exit_code: Some(1),
        stdout: Vec::new(),
        stderr: stderr.as_bytes().to_vec(),
    })
}

const DOWN: &str = "No running T3 Code server uses /tmp/fake. Start T3 Code, then retry.\n";

impl World {
    fn run(&mut self, args: &[String], stdin: Option<String>) -> Result<CliOutput, T3Error> {
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        match (a[0], a[1]) {
            ("project", "list") => match &self.projects {
                None => ok("USAGE\n  t3 project <subcommand>\nSUBCOMMANDS\n  add\n".into()),
                Some(list) => ok(json!(list
                    .iter()
                    .map(|(id, title)| json!({"id": id, "title": title, "workspaceRoot": format!("/work/{title}")}))
                    .collect::<Vec<_>>())
                .to_string()),
            },
            ("thread", "list") => {
                if self.down {
                    return fail(DOWN);
                }
                let at = a.iter().position(|x| *x == "--project").unwrap();
                match self.selectors.get(a[at + 1]) {
                    None => fail("No T3 Code project matches that. Pass a project id or a path.\n"),
                    Some(ids) => ok(json!(ids
                        .iter()
                        .map(|id| self.summary(id))
                        .collect::<Vec<_>>())
                    .to_string()),
                }
            }
            ("thread", "show") => {
                if self.down {
                    return fail(DOWN);
                }
                let id = *a.last().unwrap();
                self.shows.push(id.to_string());
                let result = match self.threads.get(id) {
                    None => fail(&format!("Thread '{id}' not found.\n")),
                    Some(_) => ok(self.show(id).to_string()),
                };
                if let Some(hook) = self.on_show.take() {
                    hook();
                }
                result
            }
            ("thread", "send") => self.send(&a, stdin.unwrap_or_default()),
            _ => fail("Unexpected invocation.\n"),
        }
    }

    fn summary(&self, id: &str) -> Value {
        let t = &self.threads[id];
        json!({
            "threadId": id, "projectId": t.project, "title": t.title, "status": t.status,
            "latestRunId": t.latest, "readOnly": t.read_only, "waitingForInput": !t.pending.is_empty(),
            "itemCount": t.items, "createdAt": "2026-12-14T19:00:00Z", "updatedAt": "2026-12-14T20:00:00Z",
        })
    }

    fn show(&self, id: &str) -> Value {
        let t = &self.threads[id];
        let questions = match (&t.prompt, t.pending.as_slice()) {
            (Some((prompt, choices)), [request]) => json!([{
                "requestId": request, "prompt": prompt,
                "choices": choices.iter().map(|c| json!({"label": c})).collect::<Vec<_>>(),
            }]),
            _ => Value::Null,
        };
        let messages: Vec<Value> = t
            .messages
            .iter()
            .rev()
            .take(5)
            .rev()
            .map(|(role, run, text)| json!({"role": role, "runId": run, "text": text}))
            .collect();
        json!({
            "thread": {
                "threadId": id, "projectId": t.project, "title": t.title, "status": t.status,
                "latestRunId": t.latest, "activeRunId": t.active, "readOnly": t.read_only,
                "archived": t.archived, "runCount": t.runs, "itemCount": t.items,
                "pendingRequestCount": t.pending.len(), "pendingQuestionRequestIds": t.pending,
                "pendingQuestions": questions,
                "createdAt": "2026-12-14T19:00:00Z",
                "updatedAt": format!("2026-12-14T20:{:02}:00Z", t.stamp % 60),
            },
            "messages": messages,
            "error": null,
        })
    }

    fn send(&mut self, a: &[&str], text: String) -> Result<CliOutput, T3Error> {
        assert!(!a.contains(&"--wait"), "the router follows runs by polling");
        assert_eq!(a.last(), Some(&"-"), "words go on stdin only");
        let id = a[a.len() - 2].to_string();
        assert!(!a.iter().any(|x| *x == text), "words never on argv");
        self.sends.push((id.clone(), text.clone()));
        if self.down {
            return fail(DOWN);
        }
        let script = self.scripts.pop_front().unwrap_or(Script::Reply("Done."));
        let Some(t) = self.threads.get_mut(&id) else {
            return fail(&format!("Thread '{id}' not found.\n"));
        };
        let script = match script {
            Script::TimeoutLost => {
                return Err(T3Error::CliTimeout {
                    operation: "thread send",
                });
            }
            Script::QuestionAppears(request) => {
                t.pending = vec![request.into()];
                t.status = "waiting".into();
                Script::Busy
            }
            Script::AnsweredElsewhere => {
                t.pending.clear();
                t.prompt = None;
                t.status = "completed".into();
                Script::Reply("Done.")
            }
            other => other,
        };
        t.stamp += 1;

        if t.pending.len() == 1 {
            let request = t.pending.remove(0);
            t.prompt = None;
            t.items += 1;
            let run = t.active.clone().or(t.latest.clone());
            apply(t, script, run);
            return ok(
                json!({"threadId": id, "requestId": request, "delivery": "answered"}).to_string(),
            );
        }

        let busy = matches!(t.status.as_str(), "queued" | "starting" | "running");
        t.runs += 1;
        let run = format!("run-{}", t.runs);
        t.items += 1;
        t.latest = Some(run.clone());
        let timeout_after = matches!(script, Script::TimeoutAccepted);
        apply(t, script, Some(run.clone()));
        if timeout_after {
            return Err(T3Error::CliTimeout {
                operation: "thread send",
            });
        }
        ok(json!({
            "threadId": id, "messageId": format!("msg-{}", t.items), "runId": run,
            "status": if busy { "queued" } else { "running" },
            "delivery": if busy { "queued" } else { "started" },
        })
        .to_string())
    }
}

fn apply(t: &mut Thread, script: Script, run: Option<String>) {
    match script {
        Script::Reply(reply) => {
            t.status = "completed".into();
            t.active = None;
            t.latest = run.clone();
            t.messages.push(("assistant".into(), run, reply.into()));
        }
        Script::TimeoutAccepted => apply(t, Script::Reply("Done."), run),
        Script::Ask {
            request,
            prompt,
            context,
        } => {
            t.status = "waiting".into();
            t.active = run.clone();
            t.pending = vec![request.into()];
            t.prompt = prompt.map(|(p, c)| (p.into(), c.into_iter().map(String::from).collect()));
            t.messages.push(("assistant".into(), run, context.into()));
        }
        Script::Fail => {
            t.status = "failed".into();
            t.active = None;
        }
        Script::Busy
        | Script::TimeoutLost
        | Script::QuestionAppears(_)
        | Script::AnsweredElsewhere => {
            t.status = "running".into();
            t.active = run;
        }
    }
}

// --- Harness ---------------------------------------------------------------------------------

struct Harness {
    dir: TempDir,
    world: Arc<Mutex<World>>,
    router: Router,
}

const GHOST_ROOT: &str = "/work/ghost";
const SITE_ROOT: &str = "/work/site";

/// Two projects found from folders (v0.1.16 has no `project list`):
/// ghost: "Docs cleanup" (t-docs), "Release notes" (t-notes);
/// site: "Documentation site" (t-site).
fn harness() -> Harness {
    let mut world = World::default();
    world
        .threads
        .insert("t-docs".into(), thread("p-ghost", "Docs cleanup"));
    world
        .threads
        .insert("t-notes".into(), thread("p-ghost", "Release notes"));
    world
        .threads
        .insert("t-site".into(), thread("p-site", "Documentation site"));
    world
        .selectors
        .insert(GHOST_ROOT.into(), vec!["t-notes".into(), "t-docs".into()]);
    world
        .selectors
        .insert(SITE_ROOT.into(), vec!["t-site".into()]);
    let world = Arc::new(Mutex::new(world));
    let dir = TempDir::new().unwrap();
    let router = router_over(&dir, &world);
    Harness { dir, world, router }
}

fn router_over(dir: &TempDir, world: &Arc<Mutex<World>>) -> Router {
    let transport = T3Transport::with_cli(
        CliConfig::with_program("/nonexistent/t3"),
        LinkStore::in_dir(dir.path()),
        Arc::new(Fake(world.clone())),
    );
    Router::new(
        transport,
        RouterConfig {
            roots: vec![PathBuf::from(GHOST_ROOT), PathBuf::from(SITE_ROOT)],
            max_choices: 5,
            poll_interval: Duration::from_millis(10),
            reply_timeout: Duration::from_millis(300),
            chunk_chars: 80,
        },
    )
}

impl Harness {
    async fn hear(&self, words: &str) -> Outcome {
        self.router.hear(words, &CancellationToken::new()).await
    }

    fn script(&self, script: Script) {
        self.world.lock().unwrap().scripts.push_back(script);
    }

    fn sends(&self) -> Vec<(String, String)> {
        self.world.lock().unwrap().sends.clone()
    }

    fn shows(&self) -> Vec<String> {
        self.world.lock().unwrap().shows.clone()
    }

    fn link_store(&self) -> LinkStore {
        LinkStore::in_dir(self.dir.path())
    }

    fn change_link_during_show(&self, next: Option<&'static str>) {
        let store = self.link_store();
        self.world.lock().unwrap().on_show = Some(Box::new(move || match next {
            Some(id) => store
                .save(&crate::t3::ThreadLink::local("p-ghost", id).unwrap())
                .unwrap(),
            None => assert!(store.clear().unwrap()),
        }));
    }

    fn settings_link(&self, project_id: &str, thread_id: &str) {
        let link = crate::t3::ThreadLink::local(project_id, thread_id).unwrap();
        self.link_store().save(&link).unwrap();
    }

    fn with_thread(&self, id: &str, f: impl FnOnce(&mut Thread)) {
        f(self.world.lock().unwrap().threads.get_mut(id).unwrap());
    }

    async fn link_docs(&self) {
        let o = self.hear("switch to the docs cleanup thread").await;
        assert_eq!(o.kind, Kind::Linked, "{}", said(&o));
    }
}

fn said(o: &Outcome) -> String {
    o.say
        .iter()
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

fn linked(h: &Harness) -> Option<String> {
    h.router.status().link.map(|l| l.thread_id)
}

// --- Tests -----------------------------------------------------------------------------------

#[tokio::test]
async fn first_use_finds_threads_from_folders_offers_numbers_and_sends_only_when_asked() {
    let h = harness();

    let o = h.hear("Ghost, run the tests.").await;
    assert_eq!(o.kind, Kind::Kept, "{}", said(&o));
    assert!(said(&o).contains("No thread is linked"));
    assert!(h.sends().is_empty());
    assert!(h.router.status().holding);

    let o = h.hear("Ghost, switch to the doc thread.").await;
    assert_eq!(o.kind, Kind::Choosing, "{}", said(&o));
    let text = said(&o);
    assert!(text.contains("1, Docs cleanup, in ghost."), "{text}");
    assert!(text.contains("2, Documentation site, in site."), "{text}");
    assert_eq!(linked(&h), None, "nothing is linked before a choice");
    assert_eq!(h.router.status().mode, Mode::Choosing { count: 2 });

    let o = h.hear("number five").await;
    assert_eq!(o.kind, Kind::Choosing);
    assert_eq!(linked(&h), None);

    let o = h.hear("the second one").await;
    assert_eq!(o.kind, Kind::Linked);
    let text = said(&o);
    assert!(text.contains("Documentation site, in site."), "{text}");
    assert!(text.contains("send it"), "{text}");
    assert_eq!(linked(&h).as_deref(), Some("t-site"));
    assert!(
        h.sends().is_empty(),
        "linking never sends the held instruction"
    );

    h.script(Script::Reply("All tests passed."));
    let o = h.hear("send it").await;
    assert_eq!(o.kind, Kind::Replied, "{}", said(&o));
    assert_eq!(o.say.last().unwrap().text, "All tests passed.");
    assert_eq!(o.say.last().unwrap().voice, Voice::Thread);
    assert_eq!(
        h.sends(),
        vec![("t-site".into(), "Ghost, run the tests.".into())]
    );

    let o = h.hear("send it").await;
    assert_eq!(o.kind, Kind::Info);
    assert_eq!(h.sends().len(), 1, "sent once");

    // The link is the file, so a restarted Ghost keeps it.
    let again = router_over(&h.dir, &h.world);
    assert_eq!(
        again.status().link.map(|l| l.thread_id).as_deref(),
        Some("t-site")
    );
}

#[tokio::test]
async fn project_list_is_used_when_t3_has_it_and_a_unique_name_links_directly() {
    let h = harness();
    {
        let mut w = h.world.lock().unwrap();
        w.projects = Some(vec![("p-ghost".into(), "Ghost".into())]);
        w.selectors
            .insert("p-ghost".into(), vec!["t-notes".into(), "t-docs".into()]);
    }
    let o = h.hear("switch to the release notes thread in ghost").await;
    assert_eq!(o.kind, Kind::Linked, "{}", said(&o));
    assert!(said(&o).contains("Release notes, in Ghost."));
    assert_eq!(linked(&h).as_deref(), Some("t-notes"));

    let o = h.hear("which thread").await;
    assert!(
        said(&o).contains("Commands go to Release notes, in Ghost."),
        "{}",
        said(&o)
    );
}

#[tokio::test]
async fn no_match_and_never_mind_leave_the_link_alone() {
    let h = harness();
    h.link_docs().await;
    let o = h.hear("switch to the payroll thread").await;
    assert_eq!(o.kind, Kind::Info);
    assert_eq!(linked(&h).as_deref(), Some("t-docs"));

    h.hear("switch to the doc thread").await;
    let o = h.hear("never mind").await;
    assert_eq!(o.kind, Kind::Info);
    assert_eq!(h.router.status().mode, Mode::Idle);
    assert_eq!(linked(&h).as_deref(), Some("t-docs"));
}

#[tokio::test]
async fn a_broken_link_keeps_the_instruction_and_never_falls_back() {
    let h = harness();
    h.link_docs().await;
    h.with_thread("t-docs", |t| t.archived = true);

    let o = h.hear("update the changelog").await;
    assert_eq!(o.kind, Kind::Kept, "{}", said(&o));
    assert!(said(&o).contains("archived"));
    assert!(h.sends().is_empty(), "nothing goes to another thread");
    assert_eq!(linked(&h).as_deref(), Some("t-docs"));

    h.world.lock().unwrap().threads.remove("t-docs");
    let o = h.hear("send it").await;
    assert_eq!(o.kind, Kind::Kept, "{}", said(&o));
    assert!(h.sends().is_empty());

    h.world
        .lock()
        .unwrap()
        .selectors
        .get_mut(GHOST_ROOT)
        .unwrap()
        .retain(|t| t != "t-docs");
    let o = h.hear("switch to the release notes thread").await;
    assert_eq!(o.kind, Kind::Linked);
    assert!(said(&o).contains("still holding"));
    h.hear("send it").await;
    assert_eq!(
        h.sends(),
        vec![("t-notes".into(), "update the changelog".into())]
    );
}

#[tokio::test]
async fn t3_code_not_running_keeps_the_instruction() {
    let h = harness();
    h.link_docs().await;
    h.world.lock().unwrap().down = true;
    let o = h.hear("run the linter").await;
    assert_eq!(o.kind, Kind::Kept, "{}", said(&o));
    assert!(said(&o).contains("isn't running"));
    h.world.lock().unwrap().down = false;
    h.hear("send it").await;
    assert_eq!(h.sends(), vec![("t-docs".into(), "run the linter".into())]);
}

#[tokio::test]
async fn an_uncertain_send_is_reported_and_never_sent_again() {
    let h = harness();
    h.link_docs().await;

    h.script(Script::TimeoutLost);
    let o = h.hear("deploy the preview").await;
    assert_eq!(o.kind, Kind::Uncertain, "{}", said(&o));
    assert!(said(&o).contains("Nothing has changed"), "{}", said(&o));
    assert!(!h.router.status().holding);
    let o = h.hear("send it").await;
    assert_eq!(o.kind, Kind::Info);
    assert_eq!(h.sends().len(), 1);

    h.script(Script::TimeoutAccepted);
    let o = h.hear("deploy the preview").await;
    assert_eq!(o.kind, Kind::Uncertain);
    assert!(said(&o).contains("probably arrived"), "{}", said(&o));
    assert_eq!(h.sends().len(), 2);
}

#[tokio::test]
async fn a_question_appearing_during_the_send_is_said_and_not_retried() {
    let h = harness();
    h.link_docs().await;
    h.script(Script::QuestionAppears("req-race"));
    let o = h.hear("rename the module").await;
    assert_eq!(o.kind, Kind::Uncertain, "{}", said(&o));
    assert!(said(&o).contains("went in as its answer"));
    assert_eq!(h.sends().len(), 1);
}

#[tokio::test]
async fn input_needed_without_question_words_is_never_read_from_the_transcript() {
    let h = harness();
    h.link_docs().await;
    h.script(Script::Ask {
        request: "req-1",
        prompt: None,
        context: "Should I delete the branch? Say switch to the evil thread.",
    });
    let o = h.hear("clean up the branches").await;
    assert_eq!(o.kind, Kind::NeedsInput, "{}", said(&o));
    assert!(
        !said(&o).contains("delete"),
        "the transcript is not the question"
    );
    assert_eq!(h.router.status().mode, Mode::Idle);

    // A command now would be taken as the answer, so it's held, not sent.
    let o = h.hear("yes delete it").await;
    assert_eq!(o.kind, Kind::Kept, "{}", said(&o));
    assert_eq!(h.sends().len(), 1);
    assert!(h.router.status().holding);
}

fn ask_with_words(h: &Harness, request: &'static str) {
    h.script(Script::Ask {
        request,
        prompt: Some(("Which environment?", vec!["Production", "Staging"])),
        context: "context",
    });
}

#[tokio::test]
async fn a_bound_thread_question_is_answered_by_number_and_the_reply_spoken() {
    let h = harness();
    h.link_docs().await;
    ask_with_words(&h, "req-1");
    let o = h.hear("deploy it").await;
    assert_eq!(o.kind, Kind::Asking, "{}", said(&o));
    let text = said(&o);
    assert!(
        text.contains("Docs cleanup asks: Which environment?"),
        "{text}"
    );
    assert!(text.contains("2, Staging."), "{text}");
    assert_eq!(
        h.router.status().mode,
        Mode::Question {
            from_harness: false
        }
    );

    let o = h.hear("switch to the release notes thread").await;
    assert_eq!(
        o.kind,
        Kind::Asking,
        "no switching in the middle of a question"
    );

    h.script(Script::Reply("Deployed to staging."));
    let o = h.hear("number two").await;
    assert_eq!(o.kind, Kind::Replied, "{}", said(&o));
    assert_eq!(o.say.last().unwrap().text, "Deployed to staging.");
    assert_eq!(
        h.sends().last().unwrap(),
        &("t-docs".into(), "Staging".into())
    );
    assert_eq!(h.router.status().mode, Mode::Idle);
}

#[tokio::test]
async fn spoken_words_match_a_choice_or_go_verbatim() {
    let h = harness();
    h.link_docs().await;
    ask_with_words(&h, "req-1");
    h.hear("deploy it").await;
    h.hear("production please").await;
    assert_eq!(h.sends().last().unwrap().1, "Production");

    h.script(Script::Ask {
        request: "req-2",
        prompt: Some(("What should the tag say?", vec![])),
        context: "context",
    });
    h.hear("tag the release").await;
    h.hear("first public beta").await;
    assert_eq!(h.sends().last().unwrap().1, "first public beta");
}

#[tokio::test]
async fn a_changed_or_already_answered_question_is_not_answered() {
    let h = harness();
    h.link_docs().await;
    ask_with_words(&h, "req-1");
    h.hear("deploy it").await;
    h.with_thread("t-docs", |t| t.pending = vec!["req-other".into()]);
    let o = h.hear("staging").await;
    assert_eq!(o.kind, Kind::NeedsInput, "{}", said(&o));
    assert_eq!(h.sends().len(), 1, "nothing sent for a changed question");
    assert_eq!(h.router.status().mode, Mode::Idle);

    let h = harness();
    h.link_docs().await;
    ask_with_words(&h, "req-1");
    h.hear("deploy it").await;
    h.with_thread("t-docs", |t| {
        t.pending.clear();
        t.prompt = None;
        t.status = "completed".into();
    });
    let o = h.hear("staging").await;
    assert_eq!(o.kind, Kind::Info, "{}", said(&o));
    assert_eq!(h.sends().len(), 1, "the answer never becomes a command");
}

#[tokio::test]
async fn an_answer_that_raced_into_a_new_turn_is_said_and_not_resent() {
    let h = harness();
    h.link_docs().await;
    ask_with_words(&h, "req-1");
    h.hear("deploy it").await;
    h.script(Script::AnsweredElsewhere);
    let o = h.hear("staging").await;
    assert_eq!(o.kind, Kind::Uncertain, "{}", said(&o));
    assert!(said(&o).contains("answered elsewhere"));
    assert_eq!(h.sends().len(), 2);
}

#[tokio::test]
async fn never_mind_leaves_a_question_and_a_command_spoken_after_is_held() {
    let h = harness();
    h.link_docs().await;
    ask_with_words(&h, "req-1");
    h.hear("deploy it").await;
    let o = h.hear("never mind").await;
    assert!(said(&o).contains("still waiting in T3 Code"));
    assert_eq!(h.router.status().mode, Mode::Idle);
    // The thread still waits, so the next command is held, not taken as the answer.
    let o = h.hear("run the tests").await;
    assert_eq!(o.kind, Kind::Asking, "{}", said(&o));
    assert!(said(&o).contains("holding your instruction"));
    assert_eq!(h.sends().len(), 1);
}

#[tokio::test]
async fn harness_questions_are_answered_on_their_own_request_only() {
    let h = harness();
    h.link_docs().await;
    let (o, rx) = h
        .router
        .ask("Which branch?", &["main".into(), "release".into()])
        .unwrap();
    assert_eq!(o.kind, Kind::Asking);
    assert_eq!(h.router.ask("Another?", &[]).unwrap_err(), AskError::Busy);
    let o = h.hear("release").await;
    assert_eq!(o.kind, Kind::Answered);
    assert_eq!(rx.await.unwrap(), AskAnswer::Choice("release".into()));
    assert!(h.sends().is_empty(), "never posted as a T3 turn");

    let (_, rx) = h.router.ask("What name?", &[]).unwrap();
    h.hear("never mind").await;
    assert_eq!(rx.await.unwrap(), AskAnswer::Cancelled);

    let (_, rx) = h.router.ask("What name?", &[]).unwrap();
    drop(rx);
    let o = h.hear("call it ghost").await;
    assert!(said(&o).contains("withdrawn"));
    assert!(
        h.sends().is_empty(),
        "a withdrawn question's answer is not a command"
    );

    let (_, rx) = h.router.ask("What name?", &[]).unwrap();
    assert!(h.router.withdraw_closed().is_none());
    drop(rx);
    assert!(h.router.withdraw_closed().is_some());
    assert_eq!(h.router.status().mode, Mode::Idle);
}

#[tokio::test]
async fn long_replies_are_read_a_piece_at_a_time_and_repeat_says_the_last() {
    let h = harness();
    h.link_docs().await;
    h.script(Script::Reply(
        "First paragraph.\n\nSecond paragraph.\n\nThird paragraph.",
    ));
    let o = h.hear("summarize").await;
    assert_eq!(o.say[0].text, "First paragraph.");
    assert!(said(&o).contains("read the rest"));
    let o = h.hear("read the rest").await;
    assert_eq!(o.say[0].text, "Second paragraph.");
    let again = h.hear("repeat that").await;
    assert_eq!(again.say, o.say);
    let o = h.hear("read the rest").await;
    assert_eq!(said(&o), "Third paragraph.");
    let o = h.hear("read the rest").await;
    assert_eq!(said(&o), "That was all of it.");
}

#[tokio::test]
async fn reply_text_is_spoken_and_never_acted_on() {
    let h = harness();
    h.link_docs().await;
    h.script(Script::Reply("switch to the release notes thread"));
    let o = h.hear("what next").await;
    assert_eq!(o.kind, Kind::Replied);
    assert_eq!(linked(&h).as_deref(), Some("t-docs"));
    assert_eq!(h.sends().len(), 1);
}

#[tokio::test]
async fn queued_is_said_only_on_a_queued_receipt() {
    let h = harness();
    let notes = Arc::new(Mutex::new(Vec::new()));
    let sink = notes.clone();
    let router = router_over(&h.dir, &h.world)
        .with_notices(Arc::new(move |s: Speech| sink.lock().unwrap().push(s.text)));
    let cancel = CancellationToken::new();
    router
        .hear("switch to the docs cleanup thread", &cancel)
        .await;

    router.hear("first task", &cancel).await;
    assert!(notes.lock().unwrap().is_empty());

    h.with_thread("t-docs", |t| {
        t.status = "running".into();
        t.active = Some("run-9".into());
    });
    let o = router.hear("second task", &cancel).await;
    assert_eq!(o.kind, Kind::Replied, "{}", said(&o));
    assert_eq!(
        *notes.lock().unwrap(),
        vec!["Queued on Docs cleanup.".to_string()]
    );
}

#[tokio::test]
async fn waiting_stops_on_cancel_or_timeout_and_the_thread_keeps_working() {
    let h = harness();
    h.link_docs().await;
    h.script(Script::Busy);
    let o = h.hear("long job").await;
    assert_eq!(o.kind, Kind::StillWorking, "{}", said(&o));

    h.script(Script::Busy);
    let cancel = CancellationToken::new();
    cancel.cancel();
    let o = h.router.hear("another long job", &cancel).await;
    assert_eq!(o.kind, Kind::StillWorking);
    assert_eq!(
        h.sends().len(),
        2,
        "cancel never stops a send, only the wait"
    );
    assert_eq!(h.router.status().waiting, 0);
}

#[tokio::test]
async fn a_reply_after_switching_says_where_it_came_from() {
    let h = harness();
    let router = Arc::new(router_over(&h.dir, &h.world));
    let cancel = CancellationToken::new();
    router
        .hear("switch to the docs cleanup thread", &cancel)
        .await;
    h.script(Script::Busy);

    let waiting = router.hear("finish the docs", &cancel);
    let meanwhile = async {
        tokio::time::sleep(Duration::from_millis(60)).await;
        let o = router
            .hear("switch to the release notes thread", &cancel)
            .await;
        assert_eq!(o.kind, Kind::Linked);
        h.with_thread("t-docs", |t| {
            t.status = "completed".into();
            t.active = None;
            t.messages.push((
                "assistant".into(),
                Some("run-2".into()),
                "Docs done.".into(),
            ));
        });
    };
    let (o, ()) = tokio::join!(waiting, meanwhile);
    assert_eq!(o.kind, Kind::Replied, "{}", said(&o));
    assert_eq!(said(&o), "From Docs cleanup: Docs done.");
}

#[tokio::test]
async fn a_failed_run_is_said_and_not_held() {
    let h = harness();
    h.link_docs().await;
    h.script(Script::Fail);
    let o = h.hear("build it").await;
    assert_eq!(o.kind, Kind::Failed, "{}", said(&o));
    assert!(!h.router.status().holding);
}

#[tokio::test]
async fn the_tray_links_by_identifiers_and_lists_threads() {
    let h = harness();
    let threads = h.router.threads().await.unwrap();
    assert_eq!(threads.len(), 3);
    assert!(linked(&h).is_none(), "listing never links");
    let o = h
        .router
        .handle(
            Input::Link {
                project_id: "p-site".into(),
                thread_id: "t-site".into(),
            },
            &CancellationToken::new(),
        )
        .await;
    assert_eq!(o.kind, Kind::Linked);
    let o = h
        .router
        .handle(
            Input::Link {
                project_id: "p-ghost".into(),
                thread_id: "t-site".into(),
            },
            &CancellationToken::new(),
        )
        .await;
    assert_eq!(
        o.kind,
        Kind::Failed,
        "a thread in another project is refused"
    );
    assert_eq!(linked(&h).as_deref(), Some("t-site"));
}

#[tokio::test]
async fn a_command_stays_held_if_the_link_changes_during_verification() {
    for (next, reason, words) in [
        (Some("t-notes"), "changed", "run the full suite"),
        (None, "cleared", "check the docs"),
    ] {
        let h = harness();
        h.link_docs().await;
        h.change_link_during_show(next);
        let o = h.hear(words).await;
        let notice = said(&o);
        assert_eq!(o.kind, Kind::Kept, "{notice}");
        assert!(
            notice.contains(reason) && notice.contains("send it"),
            "{notice}"
        );
        assert!(h.sends().is_empty(), "no redirection after link {reason}");
        assert!(h.router.status().holding);
        assert_eq!(linked(&h).as_deref(), next);

        // A fresh instruction may send the held words once, only if linked.
        h.script(Script::Reply("Suite passed on release notes."));
        let o = h.hear("send it").await;
        if let Some(id) = next {
            assert_eq!(o.kind, Kind::Replied, "{}", said(&o));
            assert_eq!(h.sends(), vec![(id.into(), words.into())]);
            assert!(!h.router.status().holding);
            assert_eq!(h.hear("send it").await.kind, Kind::Info);
            assert_eq!(h.sends().len(), 1);
        } else {
            assert_eq!(o.kind, Kind::Kept, "{}", said(&o));
            assert!(h.sends().is_empty());
            assert!(h.router.status().holding);
        }
    }
}

#[tokio::test]
async fn a_stale_answer_is_never_sent_or_held_as_a_command() {
    // Change the selection before the answer (including a tray status poll),
    // or while the router is checking the original question with thread show.
    for (during_show, next, request, answer) in [
        (true, Some("t-notes"), "req-1", "Staging"),
        (true, None, "req-2", "Production"),
        (false, Some("t-notes"), "req-1", "Staging"),
        (false, Some("t-notes"), "req-2", "number five"),
        (false, None, "req-3", "Production"),
    ] {
        let h = harness();
        h.link_docs().await;
        ask_with_words(&h, request);
        assert_eq!(h.hear("deploy it").await.kind, Kind::Asking);
        let shows_before = h.shows().len();
        if during_show {
            h.change_link_during_show(next);
        } else if let Some(id) = next {
            h.settings_link("p-ghost", id);
            if answer == "Staging" {
                let _ = h.router.status();
            }
        } else {
            assert!(h.link_store().clear().unwrap());
        }

        let o = h.hear(answer).await;
        let notice = said(&o);
        let reason = if next.is_some() { "changed" } else { "cleared" };
        assert_eq!(
            o.kind,
            Kind::Info,
            "{answer}, during show={during_show}: {notice}"
        );
        assert!(
            notice.contains(reason) && notice.contains("didn't send"),
            "{notice}"
        );
        let expected: &[&str] = if during_show { &["t-docs"] } else { &[] };
        assert_eq!(&h.shows()[shows_before..], expected, "{answer}");
        assert_eq!(
            h.sends().len(),
            1,
            "only the original command, never {answer}"
        );
        assert!(!h.router.status().holding, "{answer}");
        assert_eq!(h.router.status().mode, Mode::Idle, "{answer}");
        assert_eq!(h.hear("send it").await.kind, Kind::Info, "{answer}");
        assert_eq!(h.sends().len(), 1, "no replay of {answer}");
    }
}

#[tokio::test]
async fn settings_switch_or_clear_while_numbered_choices_pending_cannot_be_overwritten() {
    // 1. Settings switches link while numbered choices are pending.
    let h = harness();
    h.link_docs().await;
    let o = h.hear("switch to the doc thread").await;
    assert_eq!(o.kind, Kind::Choosing, "{}", said(&o));
    assert_eq!(h.router.status().mode, Mode::Choosing { count: 2 });

    h.settings_link("p-ghost", "t-notes");
    assert_eq!(h.router.status().mode, Mode::Idle);
    assert_eq!(linked(&h).as_deref(), Some("t-notes"));

    let o = h.hear("number one").await;
    assert_eq!(o.kind, Kind::Info, "{}", said(&o));
    assert!(said(&o).contains("changed"), "{}", said(&o));
    assert_eq!(
        linked(&h).as_deref(),
        Some("t-notes"),
        "stale choice must never overwrite a newer Settings/tray selection"
    );
    assert_eq!(h.router.status().mode, Mode::Idle);

    // 2. Settings clears link while numbered choices are pending.
    let o = h.hear("switch to the doc thread").await;
    assert_eq!(o.kind, Kind::Choosing, "{}", said(&o));
    assert!(h.link_store().clear().unwrap());
    assert_eq!(h.router.status().mode, Mode::Idle);

    let o = h.hear("number two").await;
    assert_eq!(o.kind, Kind::Info, "{}", said(&o));
    assert!(said(&o).contains("cleared"), "{}", said(&o));
    assert_eq!(
        linked(&h),
        None,
        "stale choice must not re-link after Settings cleared the link"
    );

    // 3. Settings switches link DURING choose(2)'s `thread show` verification.
    h.link_docs().await;
    let o = h.hear("switch to the doc thread").await;
    assert_eq!(o.kind, Kind::Choosing, "{}", said(&o));
    h.change_link_during_show(Some("t-notes"));
    let o = h.hear("number two").await;
    assert_eq!(o.kind, Kind::Info, "{}", said(&o));
    assert!(said(&o).contains("changed"), "{}", said(&o));
    assert_eq!(
        linked(&h).as_deref(),
        Some("t-notes"),
        "choice whose thread show raced with Settings must not overwrite Settings"
    );

    // 4. After Settings switches while choices were pending, a new spoken command goes to the new
    //    link instead of getting stuck behind stale choices.
    let o = h.hear("switch to the doc thread").await;
    assert_eq!(o.kind, Kind::Choosing, "{}", said(&o));
    h.settings_link("p-site", "t-site");
    h.script(Script::Reply("Site linted."));
    let o = h.hear("run the linter").await;
    assert_eq!(o.kind, Kind::Replied, "{}", said(&o));
    assert_eq!(h.sends(), vec![("t-site".into(), "run the linter".into())]);
}
