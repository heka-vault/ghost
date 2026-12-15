use super::*;

#[test]
fn projection_requires_complete_pixels() {
    let plane = Plane {
        monitor: [-800, 0, 800, 500],
        window: [-790, 20, 300, 200],
        pixels: [1000, 625],
    };
    for (rect, result) in [
        ([0, 0, 100, 40], Some([13, 25, 124, 50])),
        ([299, 0, 2, 50], None),
        ([0, 0, 0, 1], None),
        ([1, 1, i32::MAX, 50], None),
    ] {
        assert_eq!(plane.pixels(rect), result, "{rect:?}");
    }
}

#[test]
fn empty_lens_and_handle_are_both_required() {
    for handle in [false, true] {
        let mut pixels = vec![255; 64 * 64 * 4];
        for x in 0..64i32 {
            for y in 0..64i32 {
                let r = (x - 23).pow(2) + (y - 23).pow(2);
                if (121..=256).contains(&r)
                    || (handle && (33..=56).contains(&x) && (x - y).abs() <= 3)
                {
                    let i = ((y * 64 + x) * 4) as usize;
                    pixels[i..i + 3].fill(0);
                }
            }
        }
        assert_eq!(
            icon::magnifier(&pixels, 64, [0, 0, 64, 64]),
            handle,
            "handle={handle}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn stop_preempts_a_hung_observer() {
    let stop = CancellationToken::new();
    let start = tokio::time::Instant::now();
    let hung = bounded::<()>(&stop, std::future::pending());
    tokio::pin!(hung);
    tokio::select! {
        biased;
        _=&mut hung=>panic!("observer returned before Stop"),
        _=tokio::task::yield_now()=>stop.cancel(),
    }
    assert!(hung.await.is_none());
    assert_eq!(start.elapsed(), Duration::ZERO);
}
