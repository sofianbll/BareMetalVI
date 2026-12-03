use super::classify_ordered;
use std::collections::HashMap;
use std::sync::{Mutex, mpsc};
use std::thread::{self, ThreadId};
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(5);
static DISPATCH: Mutex<()> = Mutex::new(());

#[test]
fn second_range_can_finish_first_without_reordering_the_batch() {
    enum Step {
        Ready,
        Wait(mpsc::Receiver<()>),
        Release(mpsc::Sender<()>),
    }

    let _dispatch = DISPATCH.lock().unwrap();
    let owner = thread::current().id();
    let (release, wait) = mpsc::channel();
    let projection = HashMap::from([(7, 70), (2, 20), (8, 80), (1, 10)]);
    let result = classify_ordered(
        vec![
            (7, Step::Ready),
            (2, Step::Wait(wait)),
            (8, Step::Ready),
            (1, Step::Release(release)),
        ],
        move |(value, step)| {
            let classify = || (projection[&value], thread::current().id());
            match step {
                Step::Ready => classify(),
                Step::Wait(done) => {
                    done.recv_timeout(WAIT)
                        .expect("second range finishes first");
                    classify()
                }
                Step::Release(done) => {
                    let output = classify();
                    done.send(()).unwrap();
                    output
                }
            }
        },
    )
    .expect("both ranges complete");

    let helper = result[2].1;
    assert_ne!(helper, owner);
    assert_eq!(
        result,
        [(70, owner), (20, owner), (80, helper), (10, helper)]
    );
}

#[test]
fn a_panicking_helper_rejects_the_whole_batch_and_is_reused() {
    fn classify(fail: bool) -> ThreadId {
        assert!(!fail, "synthetic helper failure");
        thread::current().id()
    }

    let _dispatch = DISPATCH.lock().unwrap();
    let helper = classify_ordered(vec![false, false], classify).unwrap()[1];
    assert_ne!(helper, thread::current().id());
    assert!(classify_ordered(vec![false, true], classify).is_none());
    assert_eq!(
        classify_ordered(vec![false, false], classify).unwrap()[1],
        helper
    );
}

#[test]
fn an_owner_panic_does_not_wait_for_its_helper() {
    enum Side {
        Owner(mpsc::Receiver<()>),
        Helper(mpsc::Sender<()>, mpsc::Receiver<()>),
    }

    fn classify(side: Side) {
        match side {
            Side::Owner(started) => {
                started.recv_timeout(WAIT).expect("helper starts");
                panic!("synthetic owner failure");
            }
            Side::Helper(started, resume) => {
                started.send(()).unwrap();
                resume
                    .recv_timeout(WAIT)
                    .expect("owner returns before helper");
            }
        }
    }

    let _dispatch = DISPATCH.lock().unwrap();
    let (started, wait) = mpsc::channel();
    let (resume, paused) = mpsc::channel();
    assert!(
        classify_ordered(
            vec![Side::Owner(wait), Side::Helper(started, paused)],
            classify,
        )
        .is_none()
    );
    resume
        .send(())
        .expect("the owner must return while the helper is still paused");
}
