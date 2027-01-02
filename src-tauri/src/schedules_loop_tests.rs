use super::*;

const NOW: i64 = 1_767_225_600_000;

#[test]
fn an_idle_scheduler_waits_for_a_change_and_a_due_one_wakes_on_time() {
    assert_eq!(tick_wait(None, false, NOW), None, "nothing armed or pending: wait for a notification without a deadline");
    assert_eq!(tick_wait(Some(NOW + 2_000), false, NOW), Some(Duration::from_secs(2)), "wakes when a near run comes due");
    assert_eq!(tick_wait(Some(NOW + 5_000), false, NOW), Some(Duration::from_secs(5)), "preserves exact short waits");
    let cap = Duration::from_secs(MAX_FUTURE_WAIT_SECONDS);
    assert_eq!(tick_wait(Some(NOW + 120_000), false, NOW), Some(Duration::from_secs(120).min(cap)), "waits under the cap stay exact");
    assert_eq!(tick_wait(Some(NOW + 12 * 60 * MINUTE), false, NOW), Some(cap), "distant 12 h schedule caps");
    assert_eq!(tick_wait(Some(NOW + DAY), false, NOW), Some(cap), "distant 24 h schedule caps");
    // Only macOS reports a wake (`power::on_wake`); elsewhere the old tick bounds suspend lateness.
    assert_eq!(MAX_FUTURE_WAIT_SECONDS, if cfg!(target_os = "macos") { 300 } else { TICK_SECONDS });
    let cadence = Some(Duration::from_secs(TICK_SECONDS));
    assert_eq!(tick_wait(Some(NOW - 1), false, NOW), cadence, "a run that could not fire is retried, not spun on");

    let pending_wait = tick_wait(None, true, NOW);
    assert_eq!(pending_wait, cadence, "a pending receipt alone wakes the idle scheduler on the cadence");
    assert!(pending_wait.unwrap() <= Duration::from_secs(TICK_SECONDS));
    assert_eq!(tick_wait(Some(NOW + 2_000), true, NOW), Some(Duration::from_secs(2)), "a nearer armed run still wins over the pending cadence");
    assert_eq!(tick_wait(Some(NOW + 120_000), true, NOW), cadence, "a pending receipt caps a distant armed wait at the cadence");
}

#[test]
fn pending_receipts_sustain_the_loop_cadence_without_armed_schedules() {
    let store = Store::open(std::path::Path::new(":memory:")).unwrap();
    assert_eq!(next_armed(&store).unwrap(), None);
    assert!(!crate::task_completion::has_pending_receipts(&store).unwrap());
    assert_eq!(tick_wait(next_armed(&store).unwrap(), false, NOW), None, "no schedule and no pending receipt waits for a change");
    set_settings(&store, &SchedulerSettings { paused: true, ..SchedulerSettings::default() }).unwrap();
    assert_eq!(next_armed(&store).unwrap(), None, "paused scheduler holds its due task schedules");
    assert_eq!(tick_wait(next_armed(&store).unwrap(), false, NOW), None, "paused with no pending receipt waits for a change");
    store.db.execute(
        "INSERT INTO extended_task_completion_receipts
           (id,run_key,session_id,project_id,scope,scope_id,channel_id,thread,outcome,text,state,attempts,last_error,slack_ts,created_at,updated_at)
         VALUES('r1','run-key-1','s1','p1','global','global','c1','t1','success','text','pending',0,'','',1,1)",
        [],
    ).unwrap();
    assert!(crate::task_completion::has_pending_receipts(&store).unwrap());
    let wait = tick_wait(next_armed(&store).unwrap(), true, NOW);
    assert_eq!(wait, Some(Duration::from_secs(TICK_SECONDS)), "pending alone arms the bounded cadence even when paused with no schedule");
    assert!(wait.unwrap() <= Duration::from_secs(TICK_SECONDS));
}

#[tokio::test]
async fn notifications_before_start_and_during_a_tick_wake_the_scheduler() {
    let store = Mutex::new(Store::open(std::path::Path::new(":memory:")).unwrap());
    let shutdown = AtomicU8::new(0);
    let changed = tokio::sync::Notify::new();
    changed.notify_one();
    let ticks = std::cell::Cell::new(0);
    let scheduler = run_loop(&store, &shutdown, &changed, || {
        let count = ticks.get() + 1;
        ticks.set(count);
        if count == 2 {
            changed.notify_one();
        }
        std::future::ready(())
    });
    tokio::pin!(scheduler);
    assert!(futures_util::poll!(scheduler).is_pending());
    assert_eq!(ticks.get(), 3, "one startup tick and one tick per stored permit");
}

#[tokio::test]
async fn shutdown_stops_the_scheduler_loop_without_extra_ticks() {
    let store = Mutex::new(Store::open(std::path::Path::new(":memory:")).unwrap());
    let shutdown = AtomicU8::new(1);
    let changed = tokio::sync::Notify::new();
    let ticks = std::cell::Cell::new(0);
    run_loop(&store, &shutdown, &changed, || {
        ticks.set(ticks.get() + 1);
        std::future::ready(())
    })
    .await;
    assert_eq!(ticks.get(), 0, "already shutting down: must exit before ticking");

    shutdown.store(0, Ordering::SeqCst);
    let scheduler = run_loop(&store, &shutdown, &changed, || {
        ticks.set(ticks.get() + 1);
        std::future::ready(())
    });
    tokio::pin!(scheduler);
    assert!(futures_util::poll!(scheduler.as_mut()).is_pending());
    assert_eq!(ticks.get(), 1);
    shutdown.store(1, Ordering::SeqCst);
    changed.notify_one();
    assert!(futures_util::poll!(scheduler).is_ready());
    assert_eq!(ticks.get(), 1, "waking for shutdown must exit without another tick");
}

#[tokio::test]
async fn a_poisoned_store_stops_the_scheduler_loop() {
    let store = Mutex::new(Store::open(std::path::Path::new(":memory:")).unwrap());
    let shutdown = AtomicU8::new(0);
    std::thread::scope(|scope| {
        let poison = scope.spawn(|| {
            let _guard = store.lock().unwrap();
            panic!("poison the scheduler store");
        });
        assert!(poison.join().is_err());
    });
    let mut ticks = 0;
    run_loop(&store, &shutdown, &tokio::sync::Notify::new(), || {
        ticks += 1;
        assert_eq!(ticks, 1, "the scheduler retried after the store was poisoned");
        std::future::ready(())
    }).await;
    assert_eq!(ticks, 1);
}

#[test]
fn only_enabled_unfinished_schedules_arm_the_loop() {
    let store = Store::open(std::path::Path::new(":memory:")).unwrap();
    store.db.execute_batch("INSERT INTO projects(id,name,path) VALUES('p1','One','/tmp/one');
        INSERT INTO sessions(id,project_id,title,provider,model,mode,status,created_at,updated_at) VALUES('a','p1','a','claude','default','ask','idle',0,0);").unwrap();
    assert_eq!(next_armed(&store).unwrap(), None);
    let input = ScheduleInput { session_id: "a".into(), prompt: "Check".into(), kind: "once".into(), run_at: Some(NOW + MINUTE), ..Default::default() };
    let schedule = create(&store, &input, "user", None, NOW).unwrap();
    assert_eq!(next_armed(&store).unwrap(), schedule.next_run_at);
    store.db.execute("UPDATE task_schedules SET enabled=0", []).unwrap();
    assert_eq!(next_armed(&store).unwrap(), None, "a disabled schedule leaves the loop idle");
    store.db.execute("UPDATE task_schedules SET enabled=1", []).unwrap();
    set_settings(&store, &SchedulerSettings { paused: true, ..SchedulerSettings::default() }).unwrap();
    assert_eq!(next_armed(&store).unwrap(), None, "a paused scheduler waits for a change");
}
