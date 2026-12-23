use super::{EXPIRE, Link, Settings, VIEW_TTL, View, frame::Analysis};
use std::time::Instant;

fn float(p: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes(p[offset..offset + 4].try_into().unwrap())
}

fn sine(rate: u32, channels: usize, right: f32) -> Analysis {
    let mut a = Analysis::new(rate, channels);
    for chunk in 0..50 {
        let mut v = Vec::new();
        for i in 0..rate / 100 {
            let time = (chunk * (rate / 100) + i) as f64 / rate as f64;
            let x = 0.5 * (std::f64::consts::TAU * 1000.0 * time).sin() as f32;
            v.push(x);
            if channels > 1 {
                v.push(right * x);
            }
        }
        a.push(&v);
    }
    a
}

#[test]
fn no_capture_until_pong_and_release_when_scope_leaves_audio() {
    let mut link = Link::default();
    let t = Instant::now();
    link.receive(b"OAS2PLOT", t);
    assert_eq!(link.active(t), None);
    link.receive(b"OAS1PONG", t);
    assert_eq!(link.active(t), Some(View::Phase));
    link.receive(b"OAS4\x00\x00\x00\x00", t);
    assert_eq!(link.active(t), Some(View::Phase));
    assert_eq!(link.active(t + VIEW_TTL), Some(View::Levels));
    assert_eq!(link.active(t + EXPIRE), None);
    link.receive(b"OAS1PONG", t + EXPIRE);
    assert_eq!(link.active(t + EXPIRE), Some(View::Levels));
}

#[test]
fn rejects_malformed_control_packets() {
    for msg in [
        b"".as_slice(),
        b"OAS4",
        b"OAS4\x40\x06\xff\x02",
        b"OAS4\xff\xff\0\0",
        b"OAS4\x40\x06\x5b\x01",
        b"OAS4\x40\x06\x00\x00\x00",
        b"OAS9FLAT",
    ] {
        assert!(View::request(msg).is_none());
    }
    assert_eq!(
        View::request(b"OAS4\x40\x06\xf6\x01"),
        Some(View::Sweep {
            us: 1600,
            threshold: -10,
            falling: true,
            legacy: false
        })
    );
}

#[test]
fn spectrum_preserves_stereo_level_and_inverted_signals() {
    for rate in [8000, 44100, 48000, 96000, 192000, 768000] {
        let mut a = sine(rate, 2, -0.5);
        let b = a.encode(42, View::Levels);
        assert_eq!(b.len(), 124);
        assert_eq!(&b[..8], b"OAS1\x2a\0\0\0");
        assert_eq!(&b[8..12], &rate.to_le_bytes());
        assert!((float(b, 12) - 1000.0).abs() < 0.8, "rate {rate} gave {}", float(b, 12));
        assert!((float(b, 16) + 1.0).abs() < 1e-5);
        assert_eq!(&b[20..28], &[188, 176, 182, 170, 2, 0, 0, 0]);
        let max = *b[28..].iter().max().unwrap();
        assert!((185..=189).contains(&max), "{max}");
        assert!(b[28 + 53..=28 + 55].contains(&max));
    }
}

#[test]
fn mono_and_inverted_stereo_land_on_correct_phase_axes() {
    for channels in [1, 2] {
        let mut a = sine(48000, channels, -1.0);
        let p = a.encode(0, View::Phase);
        assert_eq!(p.len(), 1092);
        assert_eq!(&p[..4], b"OAS2");
        assert_eq!(p[24], channels as u8);
        let dots: Vec<_> = (0..88 * 88).filter(|k| p[124 + k / 8] & (1 << (k % 8)) != 0).collect();
        assert!(dots.len() > 10);
        assert!(dots.iter().all(|i| if channels == 1 { i % 88 == 44 } else { i / 88 == 44 }));
    }
}

#[test]
fn sweep_trigger_and_view_switches_clear_stale_bytes() {
    let mut a = sine(48000, 2, -1.0);
    for us in [100, 1600, 2000, 5000, 20000] {
        for falling in [false, true] {
            let p = a.encode(
                0,
                View::Sweep {
                    us,
                    threshold: 0,
                    falling,
                    legacy: false,
                },
            );
            assert_eq!(&p[..4], b"OAS4");
            assert_eq!(p.len(), 1404);
            assert_eq!(&p[26..28], &us.to_le_bytes());
            assert_eq!(p[25], 2 + u8::from(falling));
            let mut hi = 0;
            for c in p[124..].as_chunks::<4>().0 {
                assert!(c[0] <= c[1] && c[2] <= c[3] && c[1] < 255 && c[3] < 255);
                hi = hi.max(c[1]);
            }
            assert!(hi >= 240);
        }
    }
    let p = a.encode(1, View::request(b"OAS3SLOW").unwrap());
    assert_eq!(&p[..4], b"OAS3");
    assert_eq!(&p[25..28], &[3, 0, 0]);
    assert_eq!(&a.encode(2, View::Levels)[25..28], &[0; 3]);
    a.clear();
    let p = a.encode(3, View::Phase);
    assert!(p[12..24].iter().chain(&p[25..]).all(|x| *x == 0));
    let p = a.encode(4, View::request(b"OAS3FAST").unwrap());
    assert!(p[124..].iter().all(|x| *x == 127));
}

#[test]
fn right_only_signal_triggers_right_and_bad_samples_are_silent() {
    let mut a = Analysis::new(48000, 2);
    a.push(&[f32::NAN, f32::INFINITY]);
    assert_eq!(&a.encode(0, View::Levels)[20..24], &[0; 4]);
    a.push(&[0.0, 0.5, 0.0, -0.5].repeat(5000));
    let p = a.encode(1, View::request(b"OAS4\xd0\x07\0\0").unwrap());
    assert_eq!(p[25], 4);
    assert_eq!(p[20], 0);
    assert_eq!(p[21], 188);
}

#[test]
fn old_settings_are_opt_in_and_destinations_are_local() {
    let old: crate::model::Settings = serde_json::from_str(r#"{"analyzer":true}"#).unwrap();
    assert_eq!(old.scope.destination(), None);
    assert_eq!(old.scope.source, super::Source::Output);
    assert!(Settings::parse("192.168.10.3").is_ok());
    for ip in ["localhost", "0.0.0.0", "255.255.255.255", "224.0.0.1", "8.8.8.8"] {
        assert!(Settings::parse(ip).is_err());
    }
}

#[test]
fn changing_source_replaces_the_route_without_enabling_a_paused_feed() {
    let mut settings: Settings = serde_json::from_str(r#"{"enabled":true,"address":"192.168.10.3"}"#).unwrap();
    let playback = settings.destination().unwrap();
    assert_eq!(playback.source, super::Source::Output);
    settings.source = super::Source::Input;
    let input = settings.destination().unwrap();
    assert_eq!(input.address, playback.address);
    assert_ne!(input, playback);
    let saved: Settings = serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
    assert_eq!(saved.destination(), Some(input));
    settings.enabled = false;
    assert_eq!(settings.destination(), None);
    settings.source = super::Source::Output;
    assert_eq!(settings.destination(), None);
}

#[test]
fn sender_stops_the_previous_source_before_switching_on_the_same_scope() {
    use super::{Sender, Source, Worker};
    use std::sync::{Arc, Mutex, mpsc};

    let mut sender = Sender::default();
    let mut settings = Settings {
        enabled: true,
        source: Source::Output,
        address: Some("192.168.10.3".parse().unwrap()),
    };
    let (quit, playback) = mpsc::channel();
    assert_eq!(
        sender.sync_with(&settings, |route| {
            assert_eq!(route.source, Source::Output);
            Ok(Worker {
                route,
                quit,
                status: Arc::new(Mutex::new("Live")),
            })
        }),
        "Live"
    );
    assert_eq!(sender.sync_with(&settings, |_| panic!("unexpected restart")), "Live");
    let (quit, mic) = mpsc::channel();
    settings.source = Source::Input;
    sender.sync_with(&settings, |route| {
        assert_eq!(playback.try_recv(), Ok(()));
        assert_eq!(route.source, Source::Input);
        Ok(Worker {
            route,
            quit,
            status: Arc::new(Mutex::new("Waiting for Audio")),
        })
    });
    settings.enabled = false;
    assert_eq!(sender.sync_with(&settings, |_| panic!("unexpected capture")), "Off");
    assert_eq!(mic.try_recv(), Ok(()));
}
