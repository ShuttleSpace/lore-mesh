#[test]
fn task_create_uses_lo_state_dir_when_configured() {
    let dir = std::env::temp_dir().join(format!("lo-ffi-task-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::env::set_var("LO_STATE_DIR", &dir);
    let mut ctx: *mut lo_ffi::LoContext = std::ptr::null_mut();
    assert_eq!(lo_ffi::lo_context_create(&mut ctx), 0);
    let mut task: *mut lo_ffi::LoTask = std::ptr::null_mut();
    assert_eq!(lo_ffi::lo_task_create(ctx, &mut task), 0);
    let mut state = 255u8;
    assert_eq!(lo_ffi::lo_task_query(task, &mut state, 1), 0);
    assert_eq!(state, 0);
    assert_eq!(lo_ffi::lo_task_release(task), 0);
    lo_ffi::lo_context_destroy(ctx);
    assert!(dir.join("state.db").exists());
    std::env::remove_var("LO_STATE_DIR");
    let _ = std::fs::remove_dir_all(&dir);
}
