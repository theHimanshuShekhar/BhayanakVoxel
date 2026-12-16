//! The bench smoke test: runs the built `client bench --short` on whatever Vulkan device there is
//! (lavapipe in CI) and checks the report's schema, the screenshots and the exit status. The
//! timings of a software driver mean nothing, so none of them are checked, except against a
//! budget that no time could meet.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

/// A budgets file in which every pass is over budget, if it is timed at all.
const IMPOSSIBLE: &str =
    "[passes]\nprimary = 1e-9\nreference = 1e-9\n[gpu_total]\nprimary = 1e-9\n";

fn scratch(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("bhayanak-bench-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn bench(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_client"))
        .arg("bench")
        .args(args)
        .output()
        .expect("the client runs")
}

fn read_report(out: &Path) -> Value {
    let text = std::fs::read_to_string(out.join("report.json")).expect("report.json was written");
    serde_json::from_str(&text).expect("the report is JSON")
}

fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("{v} is not a string"))
}

fn number(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("{v} is not a number"))
}

/// A stat that is a number, or null when nothing was timed.
fn number_or_null(v: &Value) {
    assert!(v.is_null() || v.is_number(), "{v}");
}

fn check_stats(stats: &Value) {
    assert!(stats["samples"].is_u64(), "{stats}");
    for key in ["mean_ms", "p95_ms", "max_ms"] {
        number_or_null(&stats[key]);
    }
}

fn check_entry(entry: &Value) {
    assert!(!string(&entry["name"]).is_empty());
    check_stats(entry);
    number_or_null(&entry["budget_ms"]);
    assert!(
        ["within", "over", "no-budget", "no-data"].contains(&string(&entry["status"])),
        "{entry}"
    );
}

/// The hash of the counts of the streaming run that is committed, which the unit tests of
/// `bench::stream` check as well (on Windows too, where there is no GPU for this test).
const GOLDEN_COUNTS: &str = include_str!("../src/bench/streaming-counts.golden");

/// The convergence phase of a `--short` run (#187): a tiny ladder on both views, with no FLIP, which
/// CI never runs (ADR 0005); what is checked is the shape of the block and the files.
fn check_convergence(convergence: &Value, out: &Path) {
    assert!(
        convergence.is_object(),
        "the phase runs unless it is left out"
    );
    assert_eq!(string(&convergence["scene"]), "patch");
    assert!(convergence["flip"].is_null(), "--short runs no FLIP");
    assert_eq!(convergence["checkpoints"], serde_json::json!([1, 4, 16]));
    assert_eq!(convergence["seeds"]["truth_a"], 1);
    assert_eq!(convergence["seeds"]["truth_b"], 2);
    assert_eq!(convergence["lines"], serde_json::json!([0.05, 0.02]));
    assert_eq!(convergence["min_line_over_floor"], 4.0);
    assert!(
        number(&convergence["wall_s"]) > 0.0,
        "the phase says how long it took"
    );
    let (width, height) = (
        convergence["width"].as_u64().unwrap(),
        convergence["height"].as_u64().unwrap(),
    );
    let views = convergence["views"].as_array().expect("views");
    // The golden, the pit and the room are drawn under the legacy sun (about 54 degrees up, 0.04
    // wide), and the report names that one. The water views (#368) are drawn under their own low sun,
    // 0.3 radians up, which the report names as it is.
    for view in views {
        if string(&view["name"]).starts_with("water_") {
            assert!(
                (number(&view["sun_elevation"]) - 0.3).abs() < 1e-6,
                "{view}"
            );
        } else {
            assert!(number(&view["sun_elevation"]) > 0.9, "{view}");
        }
        assert!(
            (number(&view["sun_angular_radius"]) - 0.04).abs() < 1e-6,
            "{view}"
        );
    }
    let names: Vec<&str> = views.iter().map(|v| string(&v["name"])).collect();
    assert_eq!(
        names,
        ["golden", "pit", "room", "water_shore", "water_open"]
    );
    for view in views {
        let name = string(&view["name"]);
        check_stats(&view["reference"]);
        check_stats(&view["gpu_total"]);
        number_or_null(&view["ms_per_mpix_per_sample"]);
        // Both views have a camera and a sun, and only the pit says what was dug.
        assert_eq!(view["camera_from"].as_array().unwrap().len(), 3);
        assert_eq!(view["pit"].is_object(), name == "pit", "{name}");
        // No FLIP: its numbers are null, the squared error is there, and no line is worked out.
        assert!(view["floor"]["flip_mean"].is_null());
        assert!(number(&view["floor"]["mse_linear"]) >= 0.0);
        assert_eq!(view["lines"], serde_json::json!([]));
        let curve = view["curve"].as_array().expect("curve");
        let samples: Vec<u64> = curve
            .iter()
            .map(|p| p["samples"].as_u64().unwrap())
            .collect();
        assert_eq!(samples, [1, 4, 16]);
        for point in curve {
            assert!(point["flip_mean"].is_null() && point["flip_p99"].is_null());
            assert!(number(&point["mse_linear"]) >= 0.0);
            number(&point["mse_linear_run_only"]);
            number_or_null(&point["gpu_s"]);
        }
        // The still view (#189): the policy ran, batches were drawn, and the policy's numbers are
        // the renderer's. FLIP's numbers are null here, as above; their count is what differs.
        let still = &view["still"];
        assert_eq!(still["batching_bit_exact"], true, "{name}");
        assert_eq!(still["hz"], 60);
        assert_eq!(number(&still["budget_ms"]), 12.0);
        assert_eq!(still["max_batch_samples"], 16);
        assert_eq!(still["still_frames"], 2);
        assert_eq!(still["fade_ms"], 150);
        assert!(
            still["accumulating_frames"].as_u64().unwrap() >= 3,
            "{name}"
        );
        assert!(
            still["frames"].as_u64().unwrap() >= still["accumulating_frames"].as_u64().unwrap()
        );
        assert_eq!(still["batch_first"], 1, "the first batch of a view is 1");
        assert!(still["batch_max"].as_u64().unwrap() <= 16);
        assert!(number(&still["frame"]["p99_ms"]) > 0.0);
        assert!(still["frame"]["samples"].as_u64().unwrap() >= 3);
        assert!(still["flip_within_target"].is_null(), "no FLIP: {name}");
        assert!(still["frame_p99_within_target"].is_boolean());
        // The cuts while the view is Still (#217): the run holds the camera and the Planet still.
        assert_eq!(still["cuts"]["total"], 0, "{name}");
        assert_eq!(still["cuts"]["view"], 0, "{name}");
        assert_eq!(still["cuts"]["scene"], 0, "{name}");
        for mark in still["marks"].as_array().unwrap() {
            assert!(mark["flip_mean"].is_null());
            assert!(mark["samples"].as_u64().unwrap() >= 1);
            assert!(number(&mark["mse_linear"]) >= 0.0);
        }
        // Primary against truth (#54): the flat ambient and the cache's GI, each in its first frame
        // and its settled one, with no FLIP in a short run but the images' brightness.
        let gi = &view["gi"];
        // And with the denoiser (#55): `raw` has none, `gi` has it with the sun's shadow rays
        // weighed as `shadow_weight` says, and `other_weight` with the other weight.
        assert_eq!(string(&gi["shadow_weight"]), "per-sample");
        assert_eq!(string(&gi["other_shadow_weight"]), "centre-cosine");
        assert!(gi["reference_64"].is_null(), "no FLIP: {name}");
        for variant in ["flat", "raw", "gi", "other_weight"] {
            for when in ["first_frame", "settled"] {
                let score = &gi[variant][when];
                assert!(score["flip"].is_null(), "no FLIP: {name} {variant} {when}");
                assert!(
                    number(&score["luminance_ratio"]) > 0.0,
                    "{name} {variant} {when}"
                );
            }
        }
        assert!(gi["gi_not_further"].is_null(), "no FLIP: {name}");
        // Primary converged (#55) is measured where `--converged-frames` asks (the short bench does
        // not): its brightness is, its FLIP is not.
        let converged = &gi["converged"];
        if !converged.is_null() {
            assert!(number(&converged["luminance_ratio"]) > 0.0, "{name}");
            assert!(converged["bias"].is_null() && converged["residual"].is_null());
            assert!(
                out.join(string(&convergence["folder"]))
                    .join(name)
                    .join("primary-converged.png")
                    .is_file(),
                "{name}/primary-converged.png"
            );
        }
        for file in [
            "primary-flat-first-frame.png",
            "primary-flat-settled.png",
            "primary-raw-first-frame.png",
            "primary-raw-settled.png",
            "primary-gi-first-frame.png",
            "primary-gi-settled.png",
            "primary-gi-centre-cosine-first-frame.png",
            "primary-gi-centre-cosine-settled.png",
        ] {
            assert!(
                out.join(string(&convergence["folder"]))
                    .join(name)
                    .join(file)
                    .is_file(),
                "{name}/{file}"
            );
        }
        // The truths with their inputs, and a picture of every checkpoint, are in the folder.
        let folder = out.join(string(&convergence["folder"])).join(name);
        for file in [
            "truth-a.png",
            "truth-a.f32",
            "truth-a.json",
            "truth-b.png",
            "truth-b.f32",
            "truth-b.json",
            "spp0001.png",
            "spp0004.png",
            "spp0016.png",
        ] {
            assert!(folder.join(file).is_file(), "{name}/{file}");
            assert!(
                view["files"].as_array().unwrap().iter().any(|f| f == file),
                "{file}"
            );
        }
        let f32s = std::fs::metadata(folder.join("truth-a.f32")).unwrap().len();
        assert_eq!(f32s, width * height * 3 * 4);
        let inputs: Value =
            serde_json::from_str(&std::fs::read_to_string(folder.join("truth-a.json")).unwrap())
                .unwrap();
        assert_eq!(inputs["seed"], 1);
        assert_eq!(inputs["samples"], convergence["truth_spp"]);
        assert!(string(&inputs["note"]).contains("never compare"));
    }
    // The curve as CSV, one row for each checkpoint of each view.
    let csv = std::fs::read_to_string(out.join(string(&convergence["csv"]))).unwrap();
    assert_eq!(csv.lines().count(), 1 + 5 * 3, "{csv}");
    assert!(csv.starts_with("view,samples,gpu_s,flip_mean,"), "{csv}");

    // The dig and the gates (#54): in a short run the dig is drawn and its frames are there, and no
    // gate is held (no FLIP says nothing of the images).
    let dig = &convergence["gi"]["edit"];
    assert!(number(&dig["voxels_dug"]) > 0.0);
    assert!(number(&dig["update_ms"]) >= 0.0);
    assert_eq!(dig["frame_ms"].as_array().unwrap().len(), 12);
    assert_eq!(dig["luminance"].as_array().unwrap().len(), 12);
    let gates = &convergence["gi"]["gates"];
    assert_eq!(gates["held"], false);
    assert_eq!(gates["over"], serde_json::json!([]));
    assert_eq!(number(&gates["primary_target_flip"]), 0.05);
    assert_eq!(number(&gates["settle_within_ms"]), 500.0);
    assert!(
        out.join(string(&convergence["folder"]))
            .join("dig/after.png")
            .is_file()
    );

    // The sun-and-sky view (#52): Primary's shadows against the Reference's direct-sun image.
    let sun = &convergence["shadows"];
    assert_eq!(string(&sun["name"]), "sun");
    assert_eq!(sun["sun_and_sky_only"], true);
    // Two shadow rays a pixel unless `--shadow-rays` said another count.
    assert_eq!(sun["shadow_rays"], 2);
    assert_eq!(sun["width"], convergence["width"]);
    // The hero sun's geometry, 8 degrees up and 0.12 wide, and not the legacy sun's.
    assert!(
        (number(&sun["sun_elevation"]) - 8f64.to_radians()).abs() < 1e-4,
        "{sun}"
    );
    assert!(
        (number(&sun["sun_angular_radius"]) - 0.12).abs() < 1e-6,
        "{sun}"
    );
    assert_eq!(sun["target_flip"], 0.05);
    assert_eq!(sun["min_line_over_floor"], 4.0);
    assert!(sun["flip"].is_null(), "--short runs no FLIP");
    assert!(sun["floor"].is_null() && sun["meets_target"].is_null());
    assert_eq!(sun["seeds"]["truth_a"], 1);
    // Primary is denoised (#55) with the weight of the sun's rays that `--shadow-weight` chose, and
    // the other weight and the denoiser off are reported beside it, with the Reference at 64 samples.
    assert_eq!(string(&sun["shadow_weight"]), "per-sample");
    assert_eq!(string(&sun["other_shadow_weight"]), "centre-cosine");
    assert!(sun["reference_64"].is_null(), "no FLIP");
    for variant in ["other_weight", "raw"] {
        for when in ["first_frame", "settled"] {
            assert!(sun[variant][when]["flip"].is_null(), "{variant} {when}");
            assert!(sun[variant][when]["edge"]["edge_pixels"].is_u64());
        }
    }
    for score in ["first_frame", "settled"] {
        assert!(sun[score]["flip"].is_null(), "{score}");
        // The shadow-edge error is made without FLIP.
        let edge = &sun[score]["edge"];
        assert!(edge["edge_pixels"].is_u64(), "{score}: {edge}");
        assert!(edge["other_mean"].is_null() || number(&edge["other_mean"]) >= 0.0);
    }
    assert!((0.0..=1.0).contains(&number(&sun["edge_share"])));
    if !sun["converged"].is_null() {
        assert!(number(&sun["converged"]["luminance_ratio"]) > 0.0);
        assert!(sun["converged"]["bias"].is_null());
    }
    let folder = out.join(string(&convergence["folder"])).join("sun");
    for file in [
        "truth-a.png",
        "unshadowed.png",
        "primary-first.png",
        "primary-settled.png",
        "primary-first-other-weight.png",
        "primary-settled-other-weight.png",
        "primary-first-no-denoiser.png",
        "primary-settled-no-denoiser.png",
        "reference-64.png",
        "edges.png",
    ] {
        assert!(folder.join(file).is_file(), "sun/{file}");
        assert!(
            sun["files"].as_array().unwrap().iter().any(|f| f == file),
            "{file}"
        );
    }
}

fn check_schema(report: &Value, out: &Path) {
    assert_eq!(report["schema_version"], 45);
    // The default is the game's own choice (#50, Part 2): hardware ray queries where the adapter
    // has them, and compute, with the reason, where it has not.
    assert_eq!(report["rt"]["requested"], "auto");
    match report["rt"]["active"].as_str().unwrap() {
        "hw" => {
            assert!(report["rt"]["fallback"].is_null());
            assert!(report["rt"]["accel"].is_object(), "{}", report["rt"]);
        }
        "compute" => {
            assert!(report["rt"]["fallback"].is_string());
            assert!(report["rt"]["accel"].is_null());
        }
        other => panic!("rt.active is {other}"),
    }
    assert!(report["rt"]["comparison"].is_null());
    // The day cycle is asked for (see its own test); the others do not.
    assert!(report["day_cycle"].is_null());
    assert!(
        report["clouds"].is_null(),
        "no cloud cases without --clouds"
    );
    assert!(report["config"]["time_of_day"].is_null());
    // The Edit stress is of the whole Planet, which the patch is not.
    assert!(report["edits"].is_null());
    assert!(report["edits_ground"].is_null());
    // The streaming mode is asked for (see its own test); the other tests do not. The real-time
    // mode takes minutes even on the test Planet, with real threads: it is not run here (a unit
    // test of the client runs it, outside the gating jobs), so its section is null, and a report of
    // the schemas before 8 is the same as this one without it.
    assert!(report["streaming"].is_null() || report["streaming"].is_object());
    assert!(report["streaming_real_time"].is_null());
    assert!(!string(&report["build"]["version"]).is_empty());
    assert!(report["build"]["commit"].is_null() || report["build"]["commit"].is_string());

    let machine = &report["machine"];
    for key in [
        "gpu",
        "device_type",
        "driver",
        "driver_info",
        "backend",
        "os",
        "arch",
    ] {
        string(&machine[key]);
    }
    assert!(!string(&machine["gpu"]).is_empty());
    assert_eq!(string(&machine["backend"]), "Vulkan");
    let timers = machine["timers_supported"].as_bool().expect("a bool");
    // What the run was held to (#264): the profile, the pinning, and the LOD bias it started at.
    let profile = &machine["profile"];
    assert!(profile["threads"].as_u64().is_some_and(|t| t >= 1));
    assert!(profile["memory_mib"].is_u64() && profile["found_memory_mib"].is_u64());
    assert!(profile["constrained"].is_boolean() && profile["ray_queries"].is_boolean());
    assert!(profile["lowered"].is_boolean());
    assert!(!string(&profile["pinning"]).is_empty());
    assert!(profile["pinned_cpus"].is_array());
    assert!(profile["starting_bias"].as_f64().is_some_and(|b| b >= 1.0));
    assert_eq!(profile["default_bias"], 1.0);

    // The GPU block (#400): the tracer, memory peaks and cap, and the clocks if the bench script
    // passed them. On the default profile the video memory is not known, so there is no cap.
    let gpu = &report["gpu"];
    assert_eq!(string(&gpu["tracer"]), string(&report["rt"]["active"]));
    assert!(
        gpu["memory_cap_mib"].is_null() || number(&gpu["memory_cap_mib"]) >= 1.0,
        "{gpu}"
    );
    // The allocator reports on Vulkan; where it cannot, both peaks are null.
    number_or_null(&gpu["memory_peak_mib"]);
    number_or_null(&gpu["memory_reserved_peak_mib"]);
    if !gpu["memory_peak_mib"].is_null() {
        assert!(number(&gpu["memory_peak_mib"]) > 0.0, "{gpu}");
        assert!(number(&gpu["memory_reserved_peak_mib"]) > 0.0, "{gpu}");
    }
    assert!(gpu["clocks"].is_null());
    assert_eq!(gpu["gates"]["over"], serde_json::json!([]));

    let config = &report["config"];
    assert!(config["width"].is_u64() && config["height"].is_u64());
    // The upscaled image is twice the traced one in each direction.
    assert_eq!(
        config["output_width"],
        config["width"].as_u64().unwrap() * 2
    );
    assert_eq!(
        config["output_height"],
        config["height"].as_u64().unwrap() * 2
    );
    assert_eq!(string(&config["scene"]), "patch");
    assert!(!string(&config["path"]).is_empty());
    assert!(config["keyframes"].as_u64().unwrap() >= 2);
    // The LOD bias is recorded (1 unless asked).
    assert_eq!(config["bias"], 1.0);
    // The scene thread's slice for taking in while the loader is backed up is recorded.
    assert_eq!(config["stream_slice_ms"], 32.0);

    check_convergence(&report["convergence"], out);

    // The sweep over heights and the cave stills are of the whole Planet; the patch has none.
    assert_eq!(report["altitudes"], serde_json::json!([]));
    assert_eq!(report["caves"], serde_json::json!([]));

    for mode in ["primary", "reference"] {
        let run = &report["modes"][mode];
        let frames = run["frames"].as_u64().expect("frames");
        let spp = run["spp"].as_u64().expect("spp");
        assert!(frames > 0 && spp > 0 && run["warmup_frames"].is_u64());
        if mode == "primary" {
            assert_eq!(spp, 1);
        }
        // Every sample is timed as a profiler frame of its own, and `Offscreen` has its times in
        // when a frame returns. So the series hold exactly the measured frames' samples: none of
        // the warm-up's, and none of the other mode's.
        let timed = frames * spp;
        check_stats(&run["frame_time"]);
        assert_eq!(run["frame_time"]["samples"], frames);
        // Following the camera with the Planet is timed on its own, a sample for each frame; the
        // patch is not drawn in levels, so it has no bricks to say.
        check_stats(&run["scene_update_ms"]);
        assert_eq!(run["scene_update_ms"]["samples"], frames);
        assert_eq!(run["lod_at_keyframes"], serde_json::json!([]));
        check_entry(&run["gpu_total"]);
        if timers {
            assert_eq!(run["gpu_total"]["samples"], timed, "{mode} gpu_total");
        }
        let passes = run["passes"].as_array().expect("passes");
        // Each mode runs the pass of its own name, and passes are listed even if untimed.
        assert!(
            passes.iter().any(|p| string(&p["name"]) == mode),
            "{mode}: {passes:?}"
        );
        // Primary mode also denoises (#55: the `denoise` pass, which the budgets file holds to
        // 1.0 ms) and upscales.
        if mode == "primary" {
            for pass in ["denoise", "upscale"] {
                assert!(
                    passes.iter().any(|p| string(&p["name"]) == pass),
                    "{pass}: {passes:?}"
                );
            }
        }
        for pass in passes {
            check_entry(pass);
            if timers {
                assert!(number(&pass["mean_ms"]) >= 0.0);
                assert!(number(&pass["max_ms"]) >= number(&pass["p95_ms"]));
                assert_eq!(pass["samples"], timed, "{mode}: {pass}");
            } else {
                assert_eq!(pass["samples"], 0);
                assert!(pass["mean_ms"].is_null());
            }
        }
    }

    let budgets = &report["budgets"];
    string(&budgets["source"]);
    assert!(budgets["ok"].is_boolean());
    assert!(budgets["failed"].is_array() && budgets["unmatched"].is_array());

    let screenshots = report["screenshots"].as_array().expect("screenshots");
    assert!(screenshots.len() >= 2);
    for shot in screenshots {
        let file = out.join(string(shot));
        let decoder =
            png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&file).unwrap()));
        let reader = decoder.read_info().expect("a PNG");
        // Primary mode presents the upscaled image; reference mode the traced one.
        let (width, height) = if string(shot).starts_with("primary") {
            (&config["output_width"], &config["output_height"])
        } else {
            (&config["width"], &config["height"])
        };
        assert_eq!(
            (reader.info().width, reader.info().height),
            (
                width.as_u64().unwrap() as u32,
                height.as_u64().unwrap() as u32
            ),
            "{shot}"
        );
    }
}

#[test]
fn the_short_bench_writes_a_report_and_screenshots_and_no_fail_ignores_the_budgets() {
    let out = scratch("report");
    std::fs::write(out.join("impossible.toml"), IMPOSSIBLE).unwrap();
    let budgets = out.join("impossible.toml");
    let run = bench(&[
        "--short",
        "--no-fail",
        "--converged-frames",
        "2",
        "--out",
        out.join("run").to_str().unwrap(),
        "--budgets",
        budgets.to_str().unwrap(),
    ]);
    assert_eq!(
        run.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );

    let report = read_report(&out.join("run"));
    check_schema(&report, &out.join("run"));
    // `--converged-frames` reaches the views and the sun view.
    for view in report["convergence"]["views"].as_array().unwrap() {
        assert_eq!(view["gi"]["converged"]["frames"], 2, "{}", view["name"]);
    }
    assert_eq!(report["convergence"]["shadows"]["converged"]["frames"], 2);
    // The report is also on stdout.
    assert_eq!(
        serde_json::from_slice::<Value>(&run.stdout).unwrap(),
        report
    );
    // The budgets could not be met: it is in the report, though the run did not fail.
    assert_eq!(report["budgets"]["ok"], false);
    // (`primary` by name: the atmosphere's tables run before it, and have a budget of their own.)
    let primary = report["modes"]["primary"]["passes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|pass| pass["name"] == "primary")
        .expect("a primary pass");
    assert_eq!(
        primary["status"],
        if report["machine"]["timers_supported"] == true {
            "over"
        } else {
            "no-data"
        }
    );
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn the_convergence_phase_can_be_left_out_and_a_truth_needs_the_phase() {
    let out = scratch("no-convergence");
    let run = bench(&[
        "--short",
        "--rt-backend",
        "compute",
        "--no-convergence",
        "--no-fail",
        "--out",
        out.join("run").to_str().unwrap(),
    ]);
    assert_eq!(run.status.code(), Some(0));
    let report = read_report(&out.join("run"));
    assert!(report["convergence"].is_null());
    assert!(!out.join("run/convergence").exists());
    assert!(!out.join("run/convergence.csv").exists());
    // A truth is the phase's: asking for one while leaving it out is a mistake, not a no-op.
    let wrong = bench(&["--short", "--no-convergence", "--truth-spp", "2048"]);
    assert_eq!(wrong.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&wrong.stderr).contains("--truth-spp"));
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn the_day_cycle_reports_a_sped_up_day_with_its_frames_exposure_and_cache() {
    // #203: a day of 4 s (240 frames) on the test Planet, at night. The software renderer is far
    // over 16.7 ms, which is the gate's business and not this test's: `--no-fail` ignores it.
    let out = scratch("day-cycle");
    let run = bench(&[
        "--short",
        "--rt-backend",
        "compute",
        "--no-fail",
        "--no-convergence",
        "--day-cycle",
        "--day-seconds",
        "4",
        "--time-of-day",
        "21",
        "--out",
        out.to_str().unwrap(),
    ]);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(0), "{stderr}");
    let report = read_report(&out);
    assert_eq!(report["config"]["time_of_day"], 21.0);
    let day = &report["day_cycle"];
    assert_eq!(day["day_seconds"], 4.0);
    // `--time-of-day` is where the cycle starts, as well as where the flight is lit.
    assert_eq!(day["start_hours"], 21.0);
    assert_eq!(day["frames"], 240);
    assert_eq!(day["frame_ms"]["samples"], 240);
    assert!(number(&day["frame_p99_ms"]) > 0.0);
    // 1.5 degrees a frame at most, which is a drift; the first frame and the key light's two changes
    // of hands are the only jumps.
    assert!(number(&day["sun_step_max_degrees"]) < 2.0);
    assert_eq!(day["sun_jumps"], 2);
    assert!(day["exposure"]["samples"].as_u64().unwrap() >= 30);
    // One rise and one fall: a handful of turns, not a wobble.
    assert!(day["exposure"]["reversals"].as_u64().unwrap() <= 6, "{day}");
    // The same day from a camera that does not move, where only the sky can change the exposure.
    let fixed = &day["exposure_fixed_camera"];
    assert!(fixed["samples"].as_u64().unwrap() >= 30, "{day}");
    assert!(fixed["reversals"].as_u64().unwrap() <= 6, "{day}");
    // The cache's follow: four times of day at the game's pace and at the sped-up one.
    assert_eq!(day["cache_follow"].as_array().unwrap().len(), 8);
    assert!(day["gates"]["over"].is_array());
    assert!(stderr.contains("day cycle:"), "{stderr}");
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn the_cloud_cases_report_the_pass_the_frame_and_what_the_march_did() {
    // #335: the seven cases on the test Planet's patch, over a few frames each. A software renderer
    // has timestamp queries or not and is far from the limits, which is the gates' business and
    // not this test's: `--no-fail` ignores them.
    let out = scratch("clouds");
    let run = bench(&[
        "--short",
        "--rt-backend",
        "compute",
        "--no-fail",
        "--no-convergence",
        "--clouds",
        "--out",
        out.to_str().unwrap(),
    ]);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(0), "{stderr}");
    let report = read_report(&out);
    let clouds = &report["clouds"];
    assert!(clouds.is_object(), "{stderr}");
    assert_eq!(number(&clouds["frame_p99_limit_ms"]), 16.7);
    let limit = number(&clouds["mean_limit_ms"]);
    assert!(limit == 2.0 || limit == 0.25, "{limit}");
    // The tier is the machine's ceiling (#337): the floor on the low end, with up to three octaves,
    // all of the cache's levels and the extras above it.
    let octaves = clouds["tier"]["octaves"].as_u64().unwrap();
    assert!((1..=3).contains(&octaves), "{octaves}");
    let cache_levels = clouds["tier"]["cache_levels"].as_u64().unwrap();
    assert!(cache_levels <= 3, "{cache_levels}");
    assert!(clouds["tier"]["ground_bounce"].is_boolean());
    assert!(clouds["tier"]["step_transmittance"].is_boolean());
    let floor = clouds["tier"]["block"] == 4;
    assert_eq!(floor, cache_levels == 0 && octaves == 1);
    // The tier's shadow map (#336): the floor's 256² of one cascade, or the machine's cascades.
    let shadow = &clouds["tier"]["shadow"];
    assert!(shadow.is_object(), "{shadow}");
    let size = shadow["size"].as_u64().unwrap();
    let cascades = shadow["cascades"].as_u64().unwrap();
    assert!(
        (256..=512).contains(&size) && (1..=3).contains(&cascades),
        "{shadow}"
    );
    assert_eq!(
        shadow["bytes"].as_u64().unwrap(),
        2 * size * size * cascades * 16
    );
    assert!(shadow["rows_per_frame"].as_u64().unwrap() < shadow["total_rows"].as_u64().unwrap());
    let cases = clouds["cases"].as_array().unwrap();
    let names: Vec<&str> = cases.iter().map(|c| string(&c["name"])).collect();
    assert_eq!(
        names,
        [
            "broken-cumulus",
            "overcast",
            "inside",
            "peak",
            "gap",
            "towers",
            "orbit"
        ]
    );
    for case in cases {
        check_stats(&case["clouds_pass"]);
        // The clouds' passes it is the sum of: the shadow map's fill is `shadow fill ms`.
        check_stats(&case["clouds_march"]);
        check_stats(&case["shadow_fill"]);
        check_stats(&case["cache_fill"]);
        check_stats(&case["sky_composite"]);
        check_stats(&case["frame_ms"]);
        number_or_null(&case["frame_p99_ms"]);
        assert!(case["frame_ms"]["samples"].as_u64().unwrap() > 0, "{case}");
        // The march ran (the diagnostic frames' counters) and dropped nothing that was not finite.
        let counters = &case["counters"];
        assert!(counters["marched_pixels"].as_u64().unwrap() > 0, "{case}");
        assert_eq!(counters["bad"], 0, "{case}");
        number_or_null(&counters["steps_per_ray_mean"]);
        assert!(counters["history_depth_rejected"].is_u64());
        // The scaling's measures (#337): where the machine has a ladder (not the floor), the cache
        // off, quarter and half resolution and the controller's own run; null on the floor.
        let scaling = &case["scaling"];
        if floor {
            assert!(scaling.is_null(), "{case}");
        } else {
            for variant in ["no_cache", "quarter", "half"] {
                check_stats(&scaling[variant]["clouds_pass"]);
                number_or_null(&scaling[variant]["frame_p99_ms"]);
            }
            number_or_null(&scaling["cache_gain"]);
            number_or_null(&scaling["half_over_quarter"]);
            let auto = &scaling["auto"];
            assert!(auto["rung"].as_u64().unwrap() < auto["rungs"].as_u64().unwrap());
            assert!(number(&auto["budget_ms"]) > 0.0);
            check_stats(&auto["clouds_pass"]);
        }
    }
    assert!(clouds["bytes"].as_u64().unwrap() > 0);
    assert!(clouds["gates"]["over"].is_array());
    // The flight itself ran under the clear sky: it has no `clouds` pass.
    let passes = report["modes"]["primary"]["passes"].as_array().unwrap();
    assert!(passes.iter().all(|p| string(&p["name"]) != "clouds"));
    assert!(stderr.contains("clouds:"), "{stderr}");
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn a_budgets_file_without_the_clouds_table_refuses_the_cloud_cases() {
    let out = scratch("clouds-no-table");
    let file = out.join("budgets.toml");
    std::fs::write(&file, "[passes]\nprimary = 1.0\n").unwrap();
    let run = bench(&[
        "--short",
        "--clouds",
        "--budgets",
        file.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(run.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&run.stderr).contains("[clouds]"));
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn a_day_of_under_four_seconds_or_without_a_cycle_is_refused() {
    for args in [
        &["--day-cycle", "--day-seconds", "3"][..],
        &["--day-seconds", "30"],
        &["--time-of-day", "25"],
    ] {
        let run = bench(args);
        assert_eq!(run.status.code(), Some(1), "{args:?}");
    }
}

#[test]
fn a_failing_convergence_phase_warns_and_leaves_the_rest_of_the_report() {
    let out = scratch("convergence-fails");
    let run_dir = out.join("run");
    std::fs::create_dir_all(&run_dir).unwrap();
    // The phase's folder cannot be made where a file of that name is.
    std::fs::write(run_dir.join("convergence"), "in the way").unwrap();
    let run = bench(&[
        "--short",
        "--rt-backend",
        "compute",
        "--no-fail",
        "--out",
        run_dir.to_str().unwrap(),
    ]);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains("the convergence phase failed"),
        "no warning: {stderr}"
    );
    let report = read_report(&run_dir);
    assert!(report["convergence"].is_null());
    assert!(
        report["modes"]["primary"]["passes"].is_array(),
        "the timed results are still there"
    );
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn a_pass_over_budget_fails_the_run_with_status_2() {
    let out = scratch("over");
    let budgets = out.join("impossible.toml");
    std::fs::write(&budgets, IMPOSSIBLE).unwrap();
    let run = bench(&[
        "--short",
        "--rt-backend",
        "compute",
        "--no-convergence",
        "--out",
        out.join("run").to_str().unwrap(),
        "--budgets",
        budgets.to_str().unwrap(),
    ]);
    assert_eq!(
        run.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    // The report is still written.
    assert_eq!(read_report(&out.join("run"))["budgets"]["ok"], false);
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn a_forced_small_memory_cap_is_the_named_gpu_memory_failure_and_the_clocks_are_recorded() {
    let out = scratch("gpu-memory-cap");
    // No pass budgets, so only the GPU memory cap can fail the run with status 2.
    let budgets = out.join("empty.toml");
    std::fs::write(&budgets, "[passes]\n").unwrap();
    let run = bench(&[
        "--short",
        "--rt-backend",
        "compute",
        "--no-convergence",
        "--video-memory-mib",
        "1",
        "--gpu-clocks",
        "210,810,215,810",
        "--out",
        out.join("run").to_str().unwrap(),
        "--budgets",
        budgets.to_str().unwrap(),
    ]);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("gpu_memory"), "{stderr}");
    let report = read_report(&out.join("run"));
    let gpu = &report["gpu"];
    assert_eq!(string(&gpu["tracer"]), "compute");
    assert_eq!(number(&gpu["memory_cap_mib"]), 1.0);
    // The cap gates the reserved peak; both peaks are in the report.
    assert!(number(&gpu["memory_reserved_peak_mib"]) > 1.0, "{gpu}");
    number_or_null(&gpu["memory_peak_mib"]);
    assert_eq!(
        gpu["clocks"],
        serde_json::json!({
            "set": {"graphics_mhz": 210, "memory_mhz": 810},
            "read": {"graphics_mhz": 215, "memory_mhz": 810}
        })
    );
    assert_eq!(gpu["gates"]["over"], serde_json::json!(["gpu_memory"]));
    // --no-fail reports the failure and exits 0.
    let no_fail = bench(&[
        "--short",
        "--rt-backend",
        "compute",
        "--no-convergence",
        "--no-fail",
        "--video-memory-mib",
        "1",
        "--out",
        out.join("no-fail").to_str().unwrap(),
        "--budgets",
        budgets.to_str().unwrap(),
    ]);
    assert_eq!(
        no_fail.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&no_fail.stderr)
    );
    assert_eq!(
        read_report(&out.join("no-fail"))["gpu"]["gates"]["over"],
        serde_json::json!(["gpu_memory"])
    );
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn a_bad_budgets_file_is_an_error_not_a_pass() {
    let out = scratch("bad");
    let budgets = out.join("bad.toml");
    std::fs::write(&budgets, "[pass]\nprimary = 1.0\n").unwrap();
    let run = bench(&[
        "--short",
        "--out",
        out.join("run").to_str().unwrap(),
        "--budgets",
        budgets.to_str().unwrap(),
    ]);
    assert_eq!(run.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&run.stderr).contains("bad.toml"));
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn a_diagnostic_run_is_marked_in_its_report_and_is_not_held_to_the_budgets() {
    let out = scratch("diag");
    let budgets = out.join("impossible.toml");
    std::fs::write(&budgets, IMPOSSIBLE).unwrap();
    let run = bench(&[
        "--short",
        "--rt-backend",
        "compute",
        "--no-convergence",
        "--out",
        out.join("run").to_str().unwrap(),
        "--budgets",
        budgets.to_str().unwrap(),
        "--diag",
        "no-flush,gap-ms=1",
    ]);
    // The budgets cannot be met, and the exit status is 0 all the same.
    assert_eq!(
        run.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let report = read_report(&out.join("run"));
    assert_eq!(
        report["config"]["diag"],
        serde_json::json!(["no-flush", "gap-ms=1"])
    );
    assert_eq!(report["budgets"]["ok"], false);
    assert_eq!(report["budgets"]["failed"], serde_json::json!([]));
    let reason = report["budgets"]["skipped"].as_str().expect("a reason");
    assert!(reason.contains("not checked"), "{reason}");
    assert!(String::from_utf8_lossy(&run.stderr).contains("WARNING: a diagnostic run"));
    // A measurement has no switches and no reason.
    let plain = scratch("plain");
    bench(&[
        "--short",
        "--rt-backend",
        "compute",
        "--no-convergence",
        "--out",
        plain.join("run").to_str().unwrap(),
    ]);
    let report = read_report(&plain.join("run"));
    assert_eq!(report["config"]["diag"], serde_json::json!([]));
    assert!(report["budgets"]["skipped"].is_null());
    let _ = std::fs::remove_dir_all(&out);
    let _ = std::fs::remove_dir_all(&plain);
}

/// The streaming section of a report made with `--streaming` (#181).
fn check_streaming(streaming: &Value) {
    // Everything outside `timing` is made by the stepped mode.
    assert_eq!(streaming["deterministic"], true);
    assert_eq!(string(&streaming["counts_hash"]), GOLDEN_COUNTS.trim());
    let series = |v: &Value| {
        for key in ["frames", "total", "max", "frames_with"] {
            assert!(v[key].is_u64(), "{v}");
        }
    };
    let schedule = &streaming["schedule"];
    for key in [
        "fill_frames",
        "steady_frames",
        "moving_frames",
        "edit_frame",
    ] {
        assert!(schedule[key].as_u64().unwrap() > 0, "{key}");
    }
    let upload = &streaming["upload"];
    series(&upload["bytes"]);
    assert!(upload["bytes"]["total"].as_u64().unwrap() > 0);
    // A buffer that fills grows alone (#145): no update is a repack of the scene, and the stepped
    // bench's walk and Edit make none of the others (a jump, other bands) either.
    assert!(upload["patch_bytes"].is_u64());
    assert_eq!(upload["rebuilds"], 0, "{upload}");
    for phase in ["fill", "steady", "moving"] {
        let misses = &streaming["soft_misses"][phase];
        series(&misses["bricks"]);
        assert_eq!(misses["by_level"].as_array().unwrap().len(), 18, "{phase}");
    }
    let rings = streaming["rings"].as_array().unwrap();
    assert_eq!(rings.len(), 18);
    for ring in rings {
        for key in ["level", "at_start", "when_complete", "at_end"] {
            assert!(ring[key].is_u64(), "{ring}");
        }
        number(&ring["band_start"]);
    }
    let work = &streaming["work"];
    for key in [
        "follow_steps",
        "follow_bricks",
        "pack_steps",
        "pack_bricks",
        "arrived_bricks",
        "upload_steps",
        "upload_bytes",
        "evict_steps",
        "evicted_units",
        "evicted_bricks",
    ] {
        assert!(work[key].is_u64(), "{key}");
    }
    assert_eq!(work["upload_bytes"], upload["bytes"]["total"]);
    let residency = &streaming["residency"];
    for key in [
        "diverged_bricks",
        "store_at_start",
        "store_when_complete",
        "store_max",
        "store_at_end",
        "budget",
        "edit_latency_frames",
    ] {
        assert!(residency[key].is_u64(), "{key}");
    }
    // The Edit is made before the frame's look and a stepped scene thread finishes its round in
    // it, so the frame that made the Edit takes it: 0, which does not show ADR 0006's bound. Results
    // are taken in the frame they are published in until #145 caps the uploads.
    assert_eq!(residency["edit_latency_frames"], 0);
    series(&residency["outbox_latency_frames"]);
    assert_eq!(residency["outbox_latency_frames"]["total"], 0);
    assert!(residency["diverged_bricks"].as_u64().unwrap() > 0);
    // The gate: no frame has a hole.
    series(&streaming["holes"]);
    assert_eq!(streaming["holes"]["total"], 0);
    // The sizing constants beside what was measured, and none of them is over.
    let checks = streaming["sizing"]["checks"].as_array().unwrap();
    let constants: Vec<&str> = checks.iter().map(|c| string(&c["constant"])).collect();
    assert_eq!(
        constants,
        [
            "BRICKS_PER_D0_SQUARED",
            "REFS_PER_BRICK",
            "WORDS_PER_BRICK",
            "STREAMED_PER_D0_SQUARED"
        ]
    );
    for check in checks {
        assert!(string(&check["field"]).starts_with("streaming.sizing.measured."));
        assert!(number(&check["measured"]) > 0.0);
        assert!(number(&check["compared"]) <= number(&check["value"]));
        assert!(number(&check["limit"]) >= number(&check["compared"]));
        assert_eq!(check["over"], false, "{check}");
    }
    // The words are counted exactly, by level, and the values are worked out from those integers.
    let measured = &streaming["sizing"]["measured"];
    for key in [
        "ring_bricks",
        "guard_bricks",
        "ring_refs_words",
        "ring_bricks_words",
        "guard_refs_words",
        "guard_bricks_words",
        "streamed",
        "streamed_at_start",
        "level_0_bricks_at_start",
        "level_0_bricks_when_complete",
    ] {
        assert!(measured[key].as_u64().unwrap() > 0, "{key}");
    }
    // A brick drawn has one reference: the words are of the scene the bricks are of.
    assert_eq!(measured["ring_refs_words"], measured["ring_bricks"]);
    assert_eq!(measured["guard_refs_words"], measured["guard_bricks"]);
    // Two counts of what an update writes: the tracer's, made where it writes to the staging belt
    // (the header and each copy, the words between joined ranges included), and the one worked out
    // from the patch before it is written (`upload_cost`, what the Linux and Windows runners
    // compare, made without a GPU). Both go over `RingPatch::copies()` and use the same header
    // size, so that they agree shows that the tracer writes each listed range and the header once
    // and that `cost()` adds them up as written, not that `copies()` is right (the stepped tests'
    // `GpuCopy::assert_is` checks that). The copies of a growth, old buffer to new, are counted
    // apart and are in neither.
    let timing = &streaming["timing"];
    assert_eq!(timing["deterministic"], false);
    assert_eq!(timing["gpu_uploaded_bytes"], upload["bytes"]["total"]);
    assert_eq!(timing["gpu_uploaded_writes"], upload["writes"]["total"]);
    assert!(timing["gpu_grown_bytes"].is_u64());
    check_stats(&timing["upload_ms"]);
    check_stats(&timing["draw_ms"]);
    assert!(timing["drawn_frames"].as_u64().unwrap() > 0);
}

#[test]
fn the_streaming_mode_reports_the_counts_of_a_stepped_run_that_has_the_committed_hash() {
    let out = scratch("streaming");
    let run = bench(&[
        "--short",
        "--streaming",
        "--no-fail",
        "--out",
        out.join("run").to_str().unwrap(),
    ]);
    assert_eq!(
        run.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let report = read_report(&out.join("run"));
    check_schema(&report, &out.join("run"));
    check_streaming(&report["streaming"]);
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn the_real_time_mode_needs_streaming_and_budgets_with_a_streaming_table() {
    // `--real-time` is a mode of the streaming bench, and `--runs` is for it.
    for args in [&["--real-time"][..], &["--streaming", "--runs", "2"]] {
        let run = bench(args);
        assert_eq!(run.status.code(), Some(1), "{args:?}");
        assert!(String::from_utf8_lossy(&run.stderr).contains("Usage: client bench"));
    }
    // Budgets with no gates for it are found out before the run, which takes minutes: with no
    // `[streaming]` table a gate would be off, and nothing would say so.
    let out = scratch("no-gates");
    let budgets = out.join("no-gates.toml");
    std::fs::write(&budgets, "[passes]\nprimary = 1.0\n").unwrap();
    let run = bench(&[
        "--short",
        "--streaming",
        "--real-time",
        "--out",
        out.join("run").to_str().unwrap(),
        "--budgets",
        budgets.to_str().unwrap(),
    ]);
    assert_eq!(run.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        stderr.contains("[streaming]") && stderr.contains("no-gates.toml"),
        "{stderr}"
    );
    assert!(!out.join("run").join("report.json").exists());
    let _ = std::fs::remove_dir_all(&out);
}
