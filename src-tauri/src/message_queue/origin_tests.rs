//! Queue origin tests: the webview names an entry but never chooses its origin, and unattended
//! text never rides an attended turn.
use super::*;
use super::tests::store;
use crate::turn_origin::{self, Origin};
use serde_json::json;

fn entry(text: &str, session_id: &str) -> QueuedMessage {
    serde_json::from_value(json!({"id":uuid::Uuid::new_v4().to_string(),"sessionId":session_id,"position":0,"text":text,"attachments":[],"createdAt":1,"updatedAt":1,"unattended":false})).unwrap()
}

/// Records `entry` as `take` would, attended.
fn taken_attended(entry: &QueuedMessage) {
    turn_origin::mark_taken(&entry.id, &entry.session_id, turn_origin::entry_digest(&entry.text, &entry.attachments), Origin::Attended);
}

#[test]
fn a_webview_supplied_origin_is_ignored() {
    // Deserialized from the webview: neither a missing nor a `false` flag counts.
    let never = entry("t", "s");
    assert!(with_native_origin(never.clone(), None).unattended, "an entry native code never handed out fails closed");
    let mine = entry("t", "s");
    taken_attended(&mine);
    assert!(!with_native_origin(QueuedMessage { unattended: true, ..mine }, None).unattended, "the same attended take restores attended");
    let source = include_str!("../message_queue.rs");
    let command = &source[source.find("pub async fn queue_restore").unwrap()..];
    assert!(command[..command.find("\n}").unwrap()].contains("restore(&store, &with_native_origin(entry, attended))"));
    let launch = include_str!("../turn_launch.rs");
    let send = &launch[launch.find("mod send_command {").unwrap()..];
    assert!(send[..send.find("\n}").unwrap()].contains("crate::turn_origin::send_origin(&session_id, queue_entry_id.as_deref(), follow_up, attended)") && send.contains("crate::turn_origin::delivered(queue_entry_id.as_deref());"));
    // A team thread's queued delivery goes through `architect_start` instead.
    let architect = include_str!("../architect.rs");
    let start = &architect[architect.find("pub async fn architect_start(").unwrap()..];
    let start = &start[..start.find("\n}").unwrap()];
    assert!(start.contains("let origin = crate::turn_origin::send_origin(&session_id, queue_entry_id.as_deref(), follow_up, attended);") && start.contains("if let Err(error) = architect_start_from(") && start.contains("None, origin,") && start.contains("crate::turn_origin::delivered(queue_entry_id.as_deref());"), "{start}");
    // No per-task mark is left for a later send to pick up.
    assert!(!source.contains(concat!("PENDING", "_UNATTENDED")));
}

#[test]
fn a_restore_with_other_text_is_unattended() {
    let mine = entry("typed here", "s");
    taken_attended(&mine);
    assert!(with_native_origin(QueuedMessage { text: "something else".into(), ..mine }, None).unattended);
}

#[test]
fn a_restore_with_other_attachments_is_unattended() {
    let mine = entry("typed here", "s");
    taken_attended(&mine);
    assert!(with_native_origin(QueuedMessage { attachments: json!([{ "path": "/etc/hosts" }]), ..mine }, None).unattended);
}

#[test]
fn a_restore_into_another_task_is_unattended() {
    let mine = entry("typed here", "s");
    taken_attended(&mine);
    assert!(with_native_origin(QueuedMessage { session_id: "other".into(), ..mine }, None).unattended);
}

#[test]
fn a_web_tab_restore_is_unattended() {
    let mine = entry("typed here", "s");
    taken_attended(&mine);
    let args = crate::web_server::web_args("queue_restore", json!({ "entry": mine, "attended": true }));
    assert_eq!(args["attended"], false, "web access forces it");
    assert!(with_native_origin(mine, args["attended"].as_bool()).unattended);
}

#[test]
fn a_follow_up_takes_its_runs_origin_and_fails_closed() {
    let task = uuid::Uuid::new_v4().to_string();
    let send_origin = |follow_up| turn_origin::send_origin(&task, None, follow_up, None).is_unattended();
    assert!(send_origin(Some(true)), "no run recorded: unattended");
    assert!(send_origin(None) && send_origin(Some(false)), "no flag: unattended");
    assert!(!turn_origin::send_origin(&task, None, None, Some(true)).is_unattended(), "the composer's own send");
    turn_origin::record_run(&task, Origin::Attended);
    assert!(!send_origin(Some(true)), "a follow-up of an attended run");
    turn_origin::record_run(&task, Origin::Unattended);
    assert!(send_origin(Some(true)), "a follow-up of an unattended run");
    assert!(turn_origin::send_origin(&task, None, Some(true), Some(true)).is_unattended(), "`attended` can't lift a follow-up");
    // Recorded once the launch is admitted, and queue_add takes the follow-up's origin.
    let lib = include_str!("../lib.rs");
    let launch = &lib[lib.find("async fn launch_operation_admitted(").unwrap()..];
    assert!(launch[..launch.find("\n}\n").unwrap()].contains("start_prepared_run(app, state, prepared, io, goal_reply, attachment_ids, attachment_text, origin).await"));
    let start = &lib[lib.find("async fn start_prepared_run(").unwrap()..];
    assert!(start[..start.find("\n}\n").unwrap()].contains("turn_origin::record_run(&session_id, origin);"));
    let source = include_str!("../message_queue.rs").split_whitespace().collect::<String>();
    let add = &source[source.find("pubasyncfnqueue_add(").unwrap()..];
    let add = &add[..add.find("#[tauri::command]").unwrap()];
    assert!(add.contains("letorigin=turn_origin::send_origin(&session_id,None,follow_up,attended);") && add.contains(",origin,)"), "{add}");
}

/// The run's steer events skip the store lock unless `settle_steer` could re-queue: the same
/// outcomes and the same record ends as calling it for every steer.
#[test]
fn only_a_failed_steer_takes_the_store_lock() {
    let (store, task) = store();
    let steer = |id: &str, status: &str| crate::providers::AgentEvent { session_id: task.clone(), kind: "steer".into(), text: format!("steer {id}"), request_id: None, data: Some(json!({"id": id, "status": status})), tool: None };
    let (delivered, failed) = (uuid::Uuid::new_v4().to_string(), uuid::Uuid::new_v4().to_string());
    turn_origin::steer_sent(&delivered, &task);
    turn_origin::steer_sent(&failed, &task);
    assert!(!crate::steer_needs_store(&steer(&delivered, "pending")), "in flight: nothing to settle");
    assert!(!crate::steer_needs_store(&steer(&delivered, "delivered")));
    assert!(!turn_origin::steer_settled(&delivered), "a delivered steer's record ends without the store");
    let mut event = steer(&failed, "failed");
    assert!(crate::steer_needs_store(&event) && settle_steer(&store, &mut event), "a failed one is re-queued under the lock");
    let mut malformed = steer(&failed, "failed");
    malformed.data = Some(json!({"status": "failed"}));
    assert!(!crate::steer_needs_store(&malformed) && !settle_steer(&store, &mut malformed));
}

#[test]
fn a_failed_unattended_steer_is_queued_again_unattended() {
    let (store, task) = store();
    let steer = |id: &str, status: &str| crate::providers::AgentEvent { session_id: task.clone(), kind: "steer".into(), text: format!("steer {id}"), request_id: None, data: Some(json!({"id": id, "status": status, "mode": "live"})), tool: None };
    turn_origin::steer_sent("theirs", &task);
    turn_origin::steer_sent("delivered", &task);
    let mut pending = steer("theirs", "pending");
    assert!(!settle_steer(&store, &mut pending), "still in flight");
    let mut failed = steer("theirs", "failed");
    assert!(settle_steer(&store, &mut failed));
    assert_eq!(failed.data.as_ref().unwrap()["requeued"], true);
    let queued = list(&store, Some(&task)).unwrap();
    assert_eq!((queued.len(), queued[0].text.as_str(), queued[0].unattended), (1, "steer theirs", true));
    assert!(!settle_steer(&store, &mut steer("theirs", "failed")), "once");
    assert!(!settle_steer(&store, &mut steer("delivered", "delivered")));
    assert!(!settle_steer(&store, &mut steer("delivered", "failed")), "a delivered steer is forgotten");
    // The composer's own steer is left to the webview.
    let mut mine = steer("mine", "failed");
    assert!(!settle_steer(&store, &mut mine));
    assert!(mine.data.as_ref().unwrap().get("requeued").is_none());
    assert_eq!(list(&store, Some(&task)).unwrap().len(), 1);
    assert!(include_str!("../lib.rs").contains("message_queue::settle_steer(&db, &mut e)"));
    assert!(include_str!("../lib.rs").contains("if e.kind == \"steer\" && steer_needs_store(&e) {"));
    // The webview queues again every failed steer native code did not, so nothing typed is lost: attended only for
    // its own (`known?.own || drawn`), otherwise with no origin, which native reads as unattended.
    let ops = include_str!("../../../src/message-queue-ops.ts");
    let event = &ops[ops.find("function steerEvent(").unwrap()..];
    let event = &event[..event.find("\n  }\n").unwrap()];
    assert!(event.contains("if (data.status === 'failed') {") && event.contains(".requeued) d.notifyError(") && event.contains("else void requeueSteer(") && event.contains("known?.submissionId, Boolean(known?.own || drawn));") && event.contains("if (settled.lost) d.notifyError(STEER_LOST);"), "{event}");
}

#[test]
fn the_webviews_automatic_follow_ups_say_so_and_its_own_failed_steer_does_not() {
    let main = include_str!("../../../src/main.ts");
    let ops = include_str!("../../../src/message-queue-ops.ts");
    let requeue = &ops[ops.find("async function requeueSteer(").unwrap()..];
    // Attended (`addQueueEntry`) only when this window sent the steer; otherwise `queue_add` without `attended`
    // (unattended, fails closed). Never a follow-up. `attended` defaults to false.
    let requeue = &requeue[..requeue.find("\n  }\n").unwrap()];
    assert!(requeue.contains("submissionId?: number, attended = false)") && requeue.contains("call<QueuedMessage>('queue_add', { sessionId, text, attachments: [] })")
      && requeue.contains("(attended ? addQueueEntry(sessionId, text) : unattended())") && !requeue.contains("followUp") && !requeue.contains("attended: true"), "{requeue}");
    let add = &ops[ops.find("function addQueueEntry(").unwrap()..];
    assert!(add[..add.find("\n  }\n").unwrap()].contains("'queue_add', { sessionId: id, text, attachments, attended: true }"));
    let limit = &main[main.find("async function continueAfterLimit(").unwrap()..];
    assert!(limit[..limit.find("\n}\n").unwrap()].contains("createdAt: at, updatedAt: at }, origin);"));
    // Only the timer's resume is automatic; a click on the banner is attended.
    assert!(main.contains("run(continueAfterLimit(task, undefined, { followUp: true }));") && main.contains("if (action === 'limit-continue') return continueAfterLimit(s, undefined, { attended: true });"));
    assert!(ops.contains("...(entry.id ? { queueEntryId: entry.id } : {}), ...(entry.takeDigest ? { queueEntryDigest: entry.takeDigest } : {}), ...origin });"));
    assert!(include_str!("../../../src/turn-checks.ts").contains("'queue_add', { sessionId, text: repairPrompt(report), attachments: [], followUp: true }"));
    // A queued entry's steer names it, so native code knows its origin.
    let steer = &ops[ops.find("async function steerQueued(").unwrap()..];
    assert!(steer[..steer.find("\n  }\n").unwrap()].contains("await steer(s, entry.text, entry.text, undefined, id);"));
    assert!(ops.contains("'steer_task', { sessionId: s.id, text, queueEntryId, attended: true }"));
    // A bot's steer is unattended.
    assert!(include_str!("../bots/gateway.rs").split_whitespace().collect::<String>().contains("session_id,text,crate::turn_origin::Origin::Unattended).await.is_ok()"));
}

#[test]
fn steering_an_unattended_entry_into_a_computer_run_is_refused() {
    let (store, task) = store();
    let theirs = add(&store, &task, "from a schedule", &json!([])).unwrap();
    let unattended = get(&store, &theirs.id).unwrap().unattended;
    let _guard = turn_origin::computer_run(&task, true);
    assert_eq!(refuse_unattended_into_computer_run(&task, Origin::from_unattended(unattended)).unwrap_err(), UNATTENDED_INTO_COMPUTER_RUN);
    assert_eq!(list(&store, Some(&task)).unwrap().len(), 1, "the entry stays queued");
    assert!(steer_unattended(&store, &task, Some(&theirs.id), Some(true)).unwrap(), "the entry's own origin, whatever the webview says");
    let source = include_str!("../message_queue.rs").split_whitespace().collect::<String>();
    let command = &source[source.find("pubasyncfnsteer_task(").unwrap()..];
    assert!(command[..command.find("pub(crate)asyncfnsteer_task_from(").unwrap()].contains("steer_unattended(&*state.store.lock().map_err(|e|e.to_string())?,&session_id,queue_entry_id.as_deref(),attended)?"));
}

#[test]
fn webview_delivery_digest_accepts_the_native_take_token_or_exact_payload() {
    let plain = turn_origin::entry_digest("hello", &json!([]));
    assert_eq!(crate::turn_launch::taken_delivery_digest("hello", None, None).unwrap(), plain);
    let hex = turn_origin::digest_hex(plain);
    assert_eq!(turn_origin::parse_digest_hex(&hex), Some(plain));
    assert!(turn_origin::parse_digest_hex("not-a-digest").is_none());
    assert_eq!(
        crate::turn_launch::taken_delivery_digest("other text", None, Some(&hex)).unwrap(),
        plain,
        "the opaque take token still names the exact native taken entry when webview content adds context",
    );
    assert!(crate::turn_launch::taken_delivery_digest("hello", None, Some("bad")).is_err());
    let images = vec!["img-1".to_string()];
    let expected = turn_origin::entry_digest("hello", &crate::bots::gateway::image_attachments(&images));
    assert_eq!(crate::turn_launch::taken_delivery_digest("hello", Some(&images), None).unwrap(), expected);
    let substituted = turn_origin::entry_digest("hello", &json!(["different"]));
    assert_ne!(substituted, plain);
}

#[test]
fn webview_and_native_delivery_callers_validate_before_promote_and_launch() {
    let launch = include_str!("../turn_launch.rs");
    let send = &launch[launch.find("pub(crate) async fn send_message(").unwrap()..];
    let send = &send[..send.find("\n    }\n}").unwrap()];
    let digest = send.find("taken_delivery_digest(").unwrap();
    let promote = send.find("promote_webview_taken_entry(").unwrap();
    let launch_call = send.find("send_message_from(").unwrap();
    let rollback = send.find("rollback_promotion(").unwrap();
    let release = send.find("release_promoted(").unwrap();
    let delivered = send.find("crate::turn_origin::delivered(").unwrap();
    assert!(digest < promote && promote < launch_call && launch_call < rollback && rollback < release && release < delivered, "{send}");
    assert!(send.contains("promote_webview_taken_entry(\n                &store, &session_id, entry_id, &text, digest,\n                image_ids.as_deref().unwrap_or(&[]), moodboard_ids.as_deref().unwrap_or(&[]),\n            )"));
    assert!(!send.contains("promote_native_taken_entry"));

    let architect = include_str!("../architect.rs");
    let start = &architect[architect.find("pub async fn architect_start(").unwrap()..];
    let start = &start[..start.find("\n}\n").unwrap()];
    let digest = start.find("taken_delivery_digest(").unwrap();
    let promote = start.find("promote_webview_taken_entry(").unwrap();
    let launch_call = start.find("architect_start_from(").unwrap();
    let rollback = start.find("rollback_promotion(").unwrap();
    let release = start.find("release_promoted(").unwrap();
    let delivered = start.find("crate::turn_origin::delivered(").unwrap();
    assert!(digest < promote && promote < launch_call && launch_call < rollback && rollback < release && release < delivered, "{start}");
    assert!(start.contains("moodboard_ids: Option<Vec<String>>") && start.contains("queue_entry_digest: Option<String>"));
    assert!(start.contains("promote_webview_taken_entry(\n            &store, &session_id, entry_id, &text, digest,\n            image_ids.as_deref().unwrap_or(&[]), moodboard_ids.as_deref().unwrap_or(&[]),\n        )"));
    assert!(!start.contains("promote_native_taken_entry"));

    let gateway = include_str!("../bots/gateway.rs");
    let taken = &gateway[gateway.find("let entry = message_queue::take(&store, &entry.id).ok()?;").unwrap()..];
    let taken = &taken[..taken.find("Some((entry, delivery))").unwrap()];
    let take = taken.find("message_queue::take(").unwrap();
    let promote = taken.find("promote_native_taken_entry(").unwrap();
    let delivered = taken.find("crate::turn_origin::delivered(Some(&entry.id))").unwrap();
    let restore = taken.find("message_queue::restore(&store, &entry)").unwrap();
    assert!(take < promote && promote < delivered && delivered < restore, "{taken}");
    assert!(!taken[..promote].contains("turn_origin::delivered"));
    assert!(gateway.contains("promote_native_taken_entry(&store, session_id, &entry)"));
    assert!(!gateway.contains("shared_channels::promote_queued_entry(") && !gateway.contains("promote_webview_taken_entry("));
}

/// With computer use off (the default, and in tests), admission marks no run: an unattended
/// steer (an agent tool, Connect, a bot) still reaches an attended run during its setup.
#[test]
fn with_computer_use_off_admission_marks_no_run() {
    assert!(!crate::computer::settings().enabled, "tests run with computer use off");
    let marks = crate::computer::tools::admission_marks(Origin::Attended, false);
    assert!(!marks && !crate::computer::tools::admission_marks(Origin::Unattended, false));
    let (state, project_id) = crate::concurrent_task_tests::test_state();
    let task = state.store.lock().unwrap().create_session(&project_id, "claude", "sonnet", "full").unwrap().id;
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let stopped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let admission = crate::RunAdmission { computer_tools: marks, ..Default::default() };
    let prepared = crate::prepare_task_run_in_project(&state, task.clone(), Some("hi".into()), Vec::new(), tx, stopped, admission).unwrap();
    assert!(refuse_unattended_into_computer_run(&task, Origin::Unattended).is_ok(), "accepted during setup");
    drop(prepared);
}

#[test]
fn a_run_refuses_unattended_steers_from_admission_before_its_host_exists() {
    let (state, project_id) = crate::concurrent_task_tests::test_state();
    let task = state.store.lock().unwrap().create_session(&project_id, "claude", "sonnet", "full").unwrap().id;
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let stopped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let admission = crate::RunAdmission { computer_tools: true, ..Default::default() };
    let prepared = crate::prepare_task_run_in_project(&state, task.clone(), Some("hi".into()), Vec::new(), tx, stopped, admission).unwrap();
    assert!(crate::run_requests::lock_agents(&state.agents).unwrap().contains_key(&task), "registered");
    assert_eq!(refuse_unattended_into_computer_run(&task, Origin::Unattended).unwrap_err(), UNATTENDED_INTO_COMPUTER_RUN, "no host was built");
    assert!(refuse_unattended_into_computer_run(&task, Origin::Attended).is_ok());
    drop(prepared);
    assert!(refuse_unattended_into_computer_run(&task, Origin::Unattended).is_ok(), "the mark ends with the run");
    // The mark is set before the run is visible to a steer, and checked under the same lock as the send.
    let lib = include_str!("../lib.rs");
    let prepare = &lib[lib.find("fn prepare_task_run_in_project(").unwrap()..];
    let mark = prepare.find("turn_origin::computer_run(&session_id, admission.computer_tools && native_desktop.is_none() && !reviewer_boundary)").unwrap();
    assert!(mark < prepare.find("agents.insert(").unwrap());
    let launch = &lib[lib.find("async fn launch_operation_admitted(").unwrap()..];
    let launch = &launch[..launch.find("\n}\n").unwrap()];
    // The cloud lookup (a store lock and a query) runs only with computer use on.
    assert!(launch.contains("let computer_tools = computer::tools::admission_marks_with(origin, || cloud_agents::transport::is_cloud(&session_id));") && launch.contains("computer_tools,\n"));
    let send = &lib[lib.find("fn prepare_send_from(").unwrap()..];
    let send = &send[..send.find("\n}\n").unwrap()];
    assert!(send.contains("let cloud = cloud_agents::load(&store, session_id)?.is_some();") && send.contains("computer_tools: computer::tools::admission_marks(origin, cloud),"));
    let source = include_str!("../message_queue.rs").split_whitespace().collect::<String>();
    let steer = &source[source.find("pub(crate)asyncfnsteer_task_from(").unwrap()..];
    let (locked, refused, sent) = (steer.find("lock_agents(&state.agents)").unwrap(), steer.find("refuse_unattended_into_computer_run(&session_id,origin)?").unwrap(), steer.find("agent.send(").unwrap());
    assert!(locked < refused && refused < sent);
}

#[test]
fn an_edit_without_a_flag_never_upgrades_an_entry() {
    let (store, session) = store();
    let queued = insert(&store, &session, "from a phone", &json!([]), Origin::Unattended).unwrap();
    update(&store, &queued.id, "edited", &json!([]), edit_origin(None)).unwrap();
    assert!(take(&store, &queued.id).unwrap().unattended, "a missing flag is unattended");
    let mine = insert(&store, &session, "typed here", &json!([]), Origin::Attended).unwrap();
    update(&store, &mine.id, "edited", &json!([]), edit_origin(Some(true))).unwrap();
    assert!(!take(&store, &mine.id).unwrap().unattended, "the window's own edit stays attended");
    assert_eq!(edit_origin(Some(false)), Origin::Unattended);
    let source = include_str!("../message_queue.rs");
    let command = &source[source.find("pub async fn queue_update").unwrap()..];
    assert!(command[..command.find("\n}").unwrap()].contains("edit_origin(attended)"));
}
