//! Standalone CPU composition and two-page output in memory, without vsync.
use crate::{
    display::{Display, Size},
    output, Image,
};
use std::time::{Duration, Instant};

fn thread_cpu() -> Duration {
    // Linux x86-64 timespec contains two signed longs.
    extern "C" {
        fn clock_gettime(id: i32, ts: *mut [i64; 2]) -> i32;
    }
    const CLOCK_THREAD_CPUTIME_ID: i32 = 3;
    let mut ts = [0; 2];
    assert_eq!(
        unsafe { clock_gettime(CLOCK_THREAD_CPUTIME_ID, &mut ts) },
        0
    );
    Duration::new(ts[0] as u64, ts[1] as u32)
}

#[derive(Clone, Copy, Debug)]
enum Work {
    Pixel,
    Move,
    FullMove,
}

fn run(width: u32, height: u32, work: Work) {
    const WARM: usize = 10;
    const N: usize = 100;
    let mut d = Display::default();
    d.size = Size { width, height };
    let mut top = Image {
        id: 1,
        w: 320,
        h: 200,
        pixels: vec![0x80ffaa55; 320 * 200],
    };
    {
        let bg = Image {
            id: 1,
            w: width,
            h: height,
            pixels: vec![0x224466; (width * height) as usize],
        };
        d.insert_window(1, 1, 0, 0, width, height).unwrap();
        d.execute(1, 8, &[1, 1], Some(&bg)).unwrap();
    }
    d.insert_window(2, 1, 100, 100, top.w, top.h).unwrap();
    d.execute(2, 8, &[1, 1], Some(&top)).unwrap();
    d.execute(2, 11, &[1, 1, 0], None).unwrap();
    d.apply_initial_focus(2, 1);
    d.track_damage();
    assert!(d.patches(true).is_none());
    let mut scene: Vec<u8> = d.desktop().into_iter().flat_map(u32::to_le_bytes).collect();
    let mut front = scene.clone();
    let mut pages = [scene.clone(), scene.clone()];
    let mut previous = Vec::new();
    let mut times = Vec::with_capacity(N);
    let mut cpu = Duration::ZERO;
    for i in 0..WARM + N {
        let begin = thread_cpu();
        let start = Instant::now();
        match work {
            Work::Pixel => {
                top.pixels[0] ^= 0x00ffffff;
                d.execute(
                    2,
                    x12_wire::PRESENT_DAMAGE,
                    &[1, 1, 320, 200, 1, 1, 0, 0, 1, 1],
                    Some(&top),
                )
                .unwrap();
            }
            _ => assert!(d.move_focus(if i % 2 == 0 { 8 } else { -8 }, 0, false)),
        }
        let mut bands = Vec::new();
        if matches!(work, Work::FullMove) {
            assert!(d.patches(true).is_none());
            assert!(super::render_packed(&d, &mut scene, width as usize * 4, 4));
            bands.push(0..scene.len());
        } else {
            super::apply_patches(
                &mut scene,
                width as usize * 4,
                4,
                d.patches(false).unwrap(),
                &mut bands,
            );
        }
        output::normalize(&mut bands);
        for r in &bands {
            front[r.clone()].copy_from_slice(&scene[r.clone()]);
        }
        let page = &mut pages[i % 2];
        for r in output::repair(&bands, &previous) {
            page[r.clone()].copy_from_slice(&front[r]);
        }
        previous = bands;
        let elapsed = start.elapsed();
        let used = thread_cpu() - begin;
        if i >= WARM {
            times.push(elapsed);
            cpu += used;
        }
        // Verify both alternating states outside the timed section.
        if i < 2 || i >= WARM + N - 2 {
            assert!(page
                .chunks_exact(4)
                .zip(d.desktop())
                .all(|(a, b)| a == b.to_le_bytes()));
        }
    }
    times.sort_unstable();
    let late = times
        .iter()
        .filter(|t| t.as_nanos() * 60 > 1_000_000_000)
        .count();
    let ms = |t: Duration| t.as_secs_f64() * 1000.;
    eprintln!(
        "{width}x{height} {work:?} cpu_ms={:.4} p50_ms={:.4} p95_ms={:.4} over_60hz={late}/{N}",
        ms(cpu) / N as f64,
        ms(times[N / 2 - 1]),
        ms(times[95 * N / 100 - 1])
    );
}

#[test]
#[ignore = "opt-in CPU timing run, see docs/PERFORMANCE.md"]
fn render_cost() {
    // Keep --include-ignored useful on small CI workers.
    let sizes: &[(u32, u32)] = if std::env::var_os("X12_RENDER_BENCH").is_some() {
        &[(1280, 720), (1920, 1080), (2560, 1440), (3840, 2160)]
    } else {
        &[(640, 400)]
    };
    for &(w, h) in sizes {
        for work in [Work::Pixel, Work::Move, Work::FullMove] {
            run(w, h, work);
        }
    }
}
