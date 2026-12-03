use super::{ConstantDraw, prepare_constants, prepare_in_order, prepare_list};
use baremetal_backend::backend::RootArgs;
use std::sync::mpsc;
use std::time::Duration;

#[test]
fn constants_keep_existing_padding_and_append_in_parameter_order() {
    let [first, second] = prepare_constants([
        vec![
            ConstantDraw {
                initial: RootArgs(vec![
                    0x11, 0x22, 0x33, 0x44, 0, 0, 0, 0, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa,
                    0xbb, 0xcc,
                ]),
                parameters: vec![vec![0x0403_0201], vec![], vec![0x0807_0605, 0x0c0b_0a09]],
            },
            ConstantDraw {
                initial: RootArgs(vec![0xf1, 0xf2, 0xf3, 0xf4]),
                parameters: vec![],
            },
        ],
        vec![],
    ])
    .expect("inline constant preparation should succeed");

    let [draw, unchanged] = first.as_slice() else {
        panic!("expected two draws in the first list");
    };
    assert_eq!(
        draw.0.as_slice(),
        &[
            0x11, 0x22, 0x33, 0x44, 0, 0, 0, 0, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc,
            1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12,
        ]
    );
    assert_eq!(unchanged.0.as_slice(), &[0xf1, 0xf2, 0xf3, 0xf4]);
    assert!(second.is_empty());
}

#[test]
fn lists_keep_input_order_when_the_second_finishes_packing_first() {
    let (packed, wait) = mpsc::channel();
    let [first, second] = prepare_in_order(
        move || {
            wait.recv_timeout(Duration::from_secs(5))
                .expect("the second list must pack without waiting for the first");
            prepare_list(vec![ConstantDraw {
                initial: RootArgs::default(),
                parameters: vec![vec![0x0403_0201]],
            }])
        },
        move || {
            let args = prepare_list(vec![ConstantDraw {
                initial: RootArgs::default(),
                parameters: vec![vec![0x0807_0605]],
            }]);
            packed.send(()).unwrap();
            args
        },
    )
    .expect("inline constant preparation should succeed");

    let ([first], [second]) = (first.as_slice(), second.as_slice()) else {
        panic!("expected one draw in each list");
    };
    assert_eq!(first.0.as_slice(), &[1, 2, 3, 4]);
    assert_eq!(second.0.as_slice(), &[5, 6, 7, 8]);
}

#[test]
fn a_panicking_worker_discards_the_candidate_without_panicking_the_caller() {
    assert!(prepare_in_order(|| panic!("synthetic worker failure"), Vec::new).is_none());
}
