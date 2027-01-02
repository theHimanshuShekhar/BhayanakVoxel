use super::*;

fn big() -> Profile {
    Profile {
        threads: 32,
        memory: 64 * GIB,
        video_memory: Some(24 * GIB),
        ray_queries: true,
    }
}

fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    move |name| {
        pairs
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.to_string())
    }
}

#[test]
fn the_low_end_profile_lowers_a_big_machine_to_the_reference_and_never_raises_a_small_one() {
    let low = from_environment(big(), env(&[(ENV_PROFILE, "low-end")]));
    assert_eq!(low, Profile::LOW_END);
    let small = Profile {
        threads: 2,
        memory: 4 * GIB,
        video_memory: Some(2 * GIB),
        ray_queries: false,
    };
    assert_eq!(from_environment(small, env(&[(ENV_PROFILE, "low")])), small);
    // A machine that does not know its video memory takes the reference's.
    let unknown = Profile {
        video_memory: None,
        ..big()
    };
    let low = from_environment(unknown, env(&[(ENV_PROFILE, "low-end")]));
    assert_eq!(low.video_memory, Some(4 * GIB));
}

#[test]
fn the_scene_budget_has_the_low_ends_512_mib_floor_and_the_default_profiles_4_gib_ceiling() {
    assert_eq!(Profile::LOW_END.scene_budget(), SCENE_FLOOR);
    assert_eq!(SCENE_FLOOR, 512 * MIB);
    assert_eq!(big().scene_budget(), SCENE_CEILING);
    assert_eq!(SCENE_CEILING, 4 * GIB);
    // Four threads or fewer is the low end, whatever the machine has.
    let small = Profile {
        threads: 4,
        memory: 64 * GIB,
        video_memory: Some(24 * GIB),
        ray_queries: true,
    };
    assert_eq!(small.scene_budget(), 512 * MIB);
    let more = Profile {
        threads: 5,
        ..small
    };
    assert_eq!(more.scene_budget(), 4 * GIB);
}

#[test]
fn the_resident_map_pages_budget_has_a_floor_and_a_ceiling() {
    let free = |memory: u64| Profile {
        memory,
        ..Profile::LOW_END
    };
    assert_eq!(Profile::LOW_END.map_pages_budget(), 320 * MIB);
    assert_eq!(free(0).map_pages_budget(), MAP_PAGES_FLOOR);
    assert_eq!(free(GIB).map_pages_budget(), MAP_PAGES_FLOOR);
    // The whole of a 1.5 GiB map, from 15 GiB free.
    assert_eq!(free(15 * GIB).map_pages_budget(), 1600 * MIB);
    assert_eq!(free(24 * GIB).map_pages_budget(), 2752 * MIB);
    assert_eq!(free(128 * GIB).map_pages_budget(), MAP_PAGES_CEILING);
    assert_eq!(free(u64::MAX).map_pages_budget(), MAP_PAGES_CEILING);
}

#[test]
fn the_scene_budget_takes_the_cards_video_memory_with_a_floor_and_a_ceiling() {
    let with = |vram: Option<u64>, ray_queries: bool| Profile {
        threads: 8,
        memory: 32 * GIB,
        video_memory: vram,
        ray_queries,
    };
    // A small card hits the floor: 512 MiB at most, never less.
    assert_eq!(with(Some(512 * MIB), true).scene_budget(), SCENE_FLOOR);
    assert_eq!(with(Some(2 * GIB), false).scene_budget(), SCENE_FLOOR);
    assert_eq!(with(Some(0), true).scene_budget(), SCENE_FLOOR);
    // A 4 GB card: VRAM less 512 MiB driver share and 1.9 GiB hardware buffers, halved.
    // The fill service's 128 MiB on such a card comes off too (#562).
    assert_eq!(
        with(Some(4 * GIB), true).scene_budget(),
        (4 * GIB - 512 * MIB - 1900 * MIB - 128 * MIB) / 2
    );
    assert_eq!(
        with(Some(4 * GIB), false).scene_budget(),
        (4 * GIB - 512 * MIB - 1100 * MIB - 128 * MIB) / 2
    );
    // 6 and 8 GiB cards: 1 GiB for the driver, and 192 and 256 MiB for the fill service.
    assert_eq!(
        with(Some(6 * GIB), true).scene_budget(),
        (6 * GIB - GIB - 1900 * MIB - 192 * MIB) / 2
    );
    assert_eq!(
        with(Some(8 * GIB), true).scene_budget(),
        (8 * GIB - GIB - 1900 * MIB - 256 * MIB) / 2
    );
    // A big card hits the ceiling, and an unknown one is the tier's budget.
    assert_eq!(with(Some(24 * GIB), true).scene_budget(), SCENE_CEILING);
    assert_eq!(with(Some(64 * GIB), false).scene_budget(), SCENE_CEILING);
    assert_eq!(with(None, true).scene_budget(), SCENE_CEILING);
}

#[test]
fn the_fill_memory_budget_has_a_floor_and_a_ceiling() {
    let with = |video_memory: Option<u64>, memory: u64| Profile {
        memory,
        video_memory,
        ..big()
    };
    assert_eq!(FILL_MEMORY_FLOOR, 96 * MIB);
    assert_eq!(FILL_MEMORY_CEILING, 512 * MIB);
    // A thirty-second of the card.
    assert_eq!(
        with(Some(GIB), 64 * GIB).fill_memory_budget(),
        FILL_MEMORY_FLOOR
    );
    assert_eq!(
        with(Some(4 * GIB), 64 * GIB).fill_memory_budget(),
        128 * MIB
    );
    assert_eq!(with(Some(8 * GIB), 8 * GIB).fill_memory_budget(), 256 * MIB);
    assert_eq!(
        with(Some(64 * GIB), 8 * GIB).fill_memory_budget(),
        FILL_MEMORY_CEILING
    );
    // Not known: a sixty-fourth of the free memory.
    assert_eq!(with(None, 4 * GIB).fill_memory_budget(), FILL_MEMORY_FLOOR);
    assert_eq!(with(None, 16 * GIB).fill_memory_budget(), 256 * MIB);
    assert_eq!(
        with(None, 128 * GIB).fill_memory_budget(),
        FILL_MEMORY_CEILING
    );
}

#[test]
fn the_single_overrides_each_lower_one_thing() {
    let p = from_environment(
        big(),
        env(&[
            (ENV_THREADS, "6"),
            (ENV_MEMORY_MIB, "8192"),
            (ENV_VIDEO_MEMORY_MIB, "4096"),
            (ENV_RAY_QUERIES, "0"),
        ]),
    );
    assert_eq!(p.threads, 6);
    assert_eq!(p.memory, 8 * GIB);
    assert_eq!(p.video_memory, Some(4 * GIB));
    assert!(!p.ray_queries);
    // More than the machine has is not more than it has.
    let p = from_environment(
        big(),
        env(&[(ENV_THREADS, "64"), (ENV_MEMORY_MIB, "1000000")]),
    );
    assert_eq!((p.threads, p.memory), (32, 64 * GIB));
}

#[test]
fn a_value_that_is_not_understood_changes_nothing() {
    let p = from_environment(
        big(),
        env(&[
            (ENV_PROFILE, "nonsense"),
            (ENV_THREADS, "0"),
            (ENV_MEMORY_MIB, "lots"),
            (ENV_RAY_QUERIES, "maybe"),
        ]),
    );
    assert_eq!(p, big());
    assert_eq!(
        from_environment(big(), env(&[(ENV_PROFILE, "auto")])),
        big()
    );
}

#[test]
fn the_thread_counts_leave_the_frame_and_simulation_threads_a_core_and_have_a_floor() {
    for (cores, bulk, loader) in [
        (1, 1, 1),
        (2, 1, 1),
        (3, 2, 1),
        (4, 3, 2),
        (8, 7, 6),
        (32, 31, 30),
    ] {
        assert_eq!(bulk_threads_for(cores), bulk, "bulk of {cores}");
        assert_eq!(loader_workers_for(cores), loader, "loader of {cores}");
    }
    assert!(threads() >= 1 && bulk_threads() >= 1 && loader_workers() >= 1);
}

#[test]
fn meminfo_is_read_in_kibibytes() {
    let text =
        "MemTotal:       16384000 kB\nMemFree:         1000 kB\nMemAvailable:   15000000 kB\n";
    assert_eq!(meminfo_kib(text, "MemAvailable"), Some(15_000_000));
    assert_eq!(meminfo_kib(text, "MemTotal"), Some(16_384_000));
    assert_eq!(meminfo_kib(text, "Nothing"), None);
}

#[test]
fn the_machine_has_threads_and_memory() {
    let found = detect();
    assert!(found.threads >= 1);
    assert!(found.memory > 0);
    // On the systems the game runs on the read of free memory works (on Windows this is
    // `GlobalMemoryStatusEx`, which CI is the first to run), and it is not the fallback's guess.
    if cfg!(any(target_os = "linux", windows)) {
        let free = available_memory().expect("the system says how much memory is free");
        assert!(free > 0);
        // Free memory moves between two reads, but it is the system's figure, not the fallback's
        // guess (the profile's 5 GiB): within a quarter of itself.
        assert!(
            found.memory.abs_diff(free) < free / 4,
            "{} and {free}",
            found.memory
        );
    }
}

#[test]
fn a_limits_room_is_the_limit_less_the_use_that_is_not_page_cache_in_either_version_of_cgroups() {
    let room = |limit, used, stat, key| cgroup_room(limit, used, stat, key);
    // v2: `memory.max` is a number or `max`.
    assert_eq!(
        room(
            Some("8589934592\n"),
            Some("1073741824\n"),
            None,
            "inactive_file"
        ),
        Some(7 * GIB)
    );
    assert_eq!(
        room(Some("max\n"), Some("1073741824\n"), None, "inactive_file"),
        None
    );
    // v1: the limit is a number near 2^63 when there is none.
    assert_eq!(
        room(
            Some("4294967296"),
            Some("1073741824"),
            None,
            "total_inactive_file"
        ),
        Some(3 * GIB)
    );
    assert_eq!(
        room(Some("9223372036854771712"), Some("1073741824"), None, "x"),
        None
    );
    // The page cache the kernel can take back is not used memory: 1 GiB used, 600 MiB of it
    // inactive files, so 3 GiB + 600 MiB of a 4 GiB limit is left.
    let stat = "anon 100\nfile 700\ninactive_file 629145600\nactive_file 5\n";
    assert_eq!(
        room(
            Some("4294967296"),
            Some("1073741824"),
            Some(stat),
            "inactive_file"
        ),
        Some(3 * GIB + 600 * (1 << 20))
    );
    // v1 names it `total_inactive_file`, and `inactive_file` there (this group's only) is not it.
    let v1 = "cache 1\ninactive_file 1\ntotal_inactive_file 629145600\n";
    assert_eq!(
        room(
            Some("4294967296"),
            Some("1073741824"),
            Some(v1),
            "total_inactive_file"
        ),
        Some(3 * GIB + 600 * (1 << 20))
    );
    // A key that is missing, or more cache than use, is no change or no room taken, not a wrap.
    assert_eq!(
        room(Some("1000"), Some("500"), Some("anon 1\n"), "inactive_file"),
        Some(500)
    );
    assert_eq!(
        room(
            Some("1000"),
            Some("500"),
            Some("inactive_file 900\n"),
            "inactive_file"
        ),
        Some(1000)
    );
    // Use over the limit is no room, not a wrap; a missing file or text is no limit.
    assert_eq!(room(Some("1000"), Some("5000"), None, "x"), Some(0));
    assert_eq!(room(None, Some("1"), None, "x"), None);
    assert_eq!(room(Some("1000"), None, None, "x"), None);
    assert_eq!(stat_value("a 1\nb 22\n", "b"), Some(22));
    assert_eq!(stat_value("a 1\nab 22\n", "b"), None);
}

#[test]
fn the_ancestors_of_a_cgroup_path_go_up_to_the_root() {
    assert_eq!(with_ancestors("/"), ["/"]);
    assert_eq!(with_ancestors(""), ["/"]);
    assert_eq!(
        with_ancestors("/user.slice/user-1000.slice/session-2.scope"),
        [
            "/user.slice/user-1000.slice/session-2.scope",
            "/user.slice/user-1000.slice",
            "/user.slice",
            "/"
        ]
    );
    assert_eq!(with_ancestors("/a/"), ["/a", "/"]);
}

/// A fake file system of the files that matter to the memory read.
fn files<'a>(list: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    move |path| {
        list.iter()
            .find(|(name, _)| *name == path)
            .map(|(_, text)| text.to_string())
    }
}

#[test]
fn the_room_is_the_least_over_the_processs_own_cgroup_and_its_ancestors_in_v2() {
    // The process is in /a/b/c. The limit of 2 GiB is on /a, which the container's runtime made;
    // /a/b/c has none (`max`) and the root has none (no file). /a/b/c has used 1.5 GiB, 1 GiB of
    // it page cache; /a has used 1.5 GiB of its own, 0.25 of it cache. The nearest group alone
    // says no limit; the least is /a's: 2 GiB less 1.25.
    let proc_cgroup = "0::/a/b/c\n";
    let fs = files(&[
        ("/sys/fs/cgroup/a/b/c/memory.max", "max\n"),
        ("/sys/fs/cgroup/a/b/c/memory.current", "1610612736\n"),
        (
            "/sys/fs/cgroup/a/b/c/memory.stat",
            "inactive_file 1073741824\n",
        ),
        ("/sys/fs/cgroup/a/memory.max", "2147483648\n"),
        ("/sys/fs/cgroup/a/memory.current", "1610612736\n"),
        ("/sys/fs/cgroup/a/memory.stat", "inactive_file 268435456\n"),
    ]);
    assert_eq!(
        container_room(&fs, proc_cgroup),
        Some(GIB * 2 - (GIB + GIB / 4))
    );
    // A nearer, smaller limit wins.
    let fs = files(&[
        ("/sys/fs/cgroup/a/b/c/memory.max", "1073741824"),
        ("/sys/fs/cgroup/a/b/c/memory.current", "536870912"),
        ("/sys/fs/cgroup/a/memory.max", "2147483648"),
        ("/sys/fs/cgroup/a/memory.current", "0"),
    ]);
    assert_eq!(container_room(&fs, proc_cgroup), Some(GIB / 2));
    // No limit anywhere is none; a path that is not visible (a container's namespace) is skipped
    // and the namespace's root is read.
    assert_eq!(container_room(files(&[]), proc_cgroup), None);
    let fs = files(&[
        ("/sys/fs/cgroup/memory.max", "4294967296"),
        ("/sys/fs/cgroup/memory.current", "1073741824"),
    ]);
    assert_eq!(container_room(&fs, proc_cgroup), Some(3 * GIB));
    assert_eq!(container_room(&fs, "0::/\n"), Some(3 * GIB));
}

#[test]
fn the_room_is_read_in_v1_from_the_memory_controllers_own_group_and_a_hybrid_has_both() {
    let proc_cgroup = "12:cpu,cpuacct:/docker/x\n11:memory:/docker/x\n0::/system.slice/x\n";
    let fs = files(&[
        // The cpu line is not read.
        (
            "/sys/fs/cgroup/cpu,cpuacct/docker/x/memory.limit_in_bytes",
            "1",
        ),
        (
            "/sys/fs/cgroup/memory/docker/x/memory.limit_in_bytes",
            "3221225472",
        ),
        (
            "/sys/fs/cgroup/memory/docker/x/memory.usage_in_bytes",
            "2147483648",
        ),
        (
            "/sys/fs/cgroup/memory/docker/x/memory.stat",
            "total_inactive_file 536870912\n",
        ),
        // No limit on the parent (v1's "no limit").
        (
            "/sys/fs/cgroup/memory/docker/memory.limit_in_bytes",
            "9223372036854771712",
        ),
        (
            "/sys/fs/cgroup/memory/docker/memory.usage_in_bytes",
            "2147483648",
        ),
        // And a v2 group of the hybrid, with the least room of them.
        ("/sys/fs/cgroup/system.slice/x/memory.max", "1073741824"),
        ("/sys/fs/cgroup/system.slice/x/memory.current", "1073741824"),
    ]);
    // v1: 3 GiB less (2 GiB less 0.5 cache) = 1.5 GiB; v2: 0. The least.
    assert_eq!(container_room(&fs, proc_cgroup), Some(0));
    assert_eq!(
        container_room(&fs, "11:memory:/docker/x\n"),
        Some(3 * GIB / 2)
    );
    // Lines that are not understood are skipped.
    assert_eq!(container_room(&fs, "nonsense\n\n"), None);
}

#[test]
fn the_processors_to_pin_to_are_the_first_of_those_allowed_and_none_if_there_is_nothing_to_cut() {
    let allowed = [2, 3, 4, 5, 6, 7];
    assert_eq!(cpus_for(&allowed, 4), Some(vec![2, 3, 4, 5]));
    assert_eq!(cpus_for(&allowed, 1), Some(vec![2]));
    assert_eq!(cpus_for(&allowed, 6), None);
    assert_eq!(cpus_for(&allowed, 9), None);
    assert_eq!(cpus_for(&allowed, 0), None);
    assert_eq!(Pinning::NotNeeded.describe(), "not pinned");
    assert_eq!(Pinning::Pinned(vec![0, 1]).describe(), "pinned to cpus 0,1");
}

/// The mask is really set: a thread of ours is held to two processors and reads them back. (The
/// whole process is not pinned here: that would hold every other test.)
#[cfg(target_os = "linux")]
#[test]
fn a_thread_is_held_to_the_processors_it_is_pinned_to() {
    std::thread::spawn(|| {
        // SAFETY: `cpu_set_t` is plain data.
        let allowed: Vec<usize> = unsafe {
            let mut set: libc::cpu_set_t = std::mem::zeroed();
            assert_eq!(
                libc::sched_getaffinity(0, size_of::<libc::cpu_set_t>(), &mut set),
                0
            );
            (0..libc::CPU_SETSIZE as usize)
                .filter(|&cpu| libc::CPU_ISSET(cpu, &set))
                .collect()
        };
        if allowed.len() < 3 {
            return; // a box of one or two processors has nothing to cut to two
        }
        let pinned = pin_tasks(2, &[0]);
        assert_eq!(pinned, Pinning::Pinned(allowed[..2].to_vec()));
        // SAFETY: as above.
        let now: Vec<usize> = unsafe {
            let mut set: libc::cpu_set_t = std::mem::zeroed();
            assert_eq!(
                libc::sched_getaffinity(0, size_of::<libc::cpu_set_t>(), &mut set),
                0
            );
            (0..libc::CPU_SETSIZE as usize)
                .filter(|&cpu| libc::CPU_ISSET(cpu, &set))
                .collect()
        };
        assert_eq!(now, allowed[..2]);
    })
    .join()
    .unwrap();
}

/// Work whose cost is very uneven: the pieces at the start are slow.
fn uneven(piece: usize) -> u64 {
    let rounds = if piece < 4 { 20_000 } else { 100 };
    (0..rounds).fold(piece as u64, |h, k| {
        h.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ k
    })
}

#[test]
fn par_pieces_gives_each_pieces_result_in_piece_order_on_any_number_of_threads() {
    let serial: Vec<u64> = (0..97).map(uneven).collect();
    for threads in [1, 2, 4, 7, 16, 200] {
        assert_eq!(par_pieces(97, threads, uneven), serial, "{threads} threads");
    }
    assert!(par_pieces(0, 4, uneven).is_empty());
}

#[test]
fn par_map_and_par_fill_do_not_depend_on_the_threads_or_the_piece_size() {
    let items: Vec<u32> = (0..10_007).collect();
    let serial: Vec<u64> = items.iter().map(|&n| uneven(n as usize % 9)).collect();
    for (piece, threads) in [(1, 1), (16, 4), (64, 3), (4096, 16), (100_000, 8)] {
        let got = par_map(&items, piece, threads, |&n| uneven(n as usize % 9));
        assert_eq!(got, serial, "map, pieces of {piece}, {threads} threads");
        let mut filled = vec![0u64; items.len()];
        par_fill(&mut filled, piece, threads, |i| uneven(i % 9));
        assert_eq!(filled, serial, "fill, pieces of {piece}, {threads} threads");
    }
}

#[test]
fn par_map_joined_is_par_map_whatever_the_threads_and_the_piece_size() {
    let items: Vec<u32> = (0..2_003).collect();
    let serial: Vec<u64> = items.iter().map(|&n| uneven(n as usize % 9)).collect();
    for (piece, threads) in [(1, 1), (4, 2), (16, 4), (64, 3), (4096, 16), (100_000, 8)] {
        let got = par_map_joined(&items, piece, threads, |&n| uneven(n as usize % 9));
        assert_eq!(got, serial, "pieces of {piece}, {threads} threads");
    }
    assert!(par_map_joined(&[] as &[u32], 4, 4, |&n| n).is_empty());
    // The caller is one of the threads: the others wait for it to have made a piece, so it does
    // (it would not if it only waited for them), and the pieces come back in order.
    let caller = std::thread::current().id();
    let caller_ran = std::sync::atomic::AtomicBool::new(false);
    let ran = par_map_joined(&[0u8, 1, 2, 3, 4, 5, 6, 7], 1, 4, |&n| {
        if std::thread::current().id() == caller {
            caller_ran.store(true, std::sync::atomic::Ordering::Release);
        } else {
            while !caller_ran.load(std::sync::atomic::Ordering::Acquire) {
                std::thread::yield_now();
            }
        }
        n
    });
    assert_eq!(ran, [0, 1, 2, 3, 4, 5, 6, 7]);
    assert!(caller_ran.load(std::sync::atomic::Ordering::Acquire));
}

#[test]
fn ranges_cover_a_length_in_pieces_of_a_fixed_size() {
    let r: Vec<_> = ranges(10, 4).collect();
    assert_eq!(r, [0..4, 4..8, 8..10]);
    assert_eq!(ranges(0, 4).count(), 0);
    assert_eq!(ranges(3, 0).count(), 3);
}

#[test]
fn a_panic_in_a_piece_is_not_lost() {
    let result = std::panic::catch_unwind(|| {
        par_pieces(8, 4, |n| {
            assert_ne!(n, 5, "piece five");
            n
        })
    });
    assert!(result.is_err());
}

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn flags_are_taken_out_of_the_arguments_wherever_they_are_and_the_rest_is_kept_in_order() {
    // Nothing asked: nothing is applied, so the profile can still be read.
    let rest = take_flags(args(&["bench", "--out", "d", "--short"])).unwrap();
    assert_eq!(rest, args(&["bench", "--out", "d", "--short"]));
    for bad in [
        &["--threads"][..],
        &["--threads", "0"],
        &["--threads=x"],
        &["--profile", "fast"],
        &["--profile"],
        &["--memory-mib", "-3"],
    ] {
        assert!(take_flags(args(bad)).is_err(), "{bad:?}");
    }
    // `--no-ray-queries=1` is not a flag of ours.
    assert_eq!(
        take_flags(args(&["--no-ray-queries=1"])).unwrap(),
        args(&["--no-ray-queries=1"])
    );
}

#[test]
fn the_low_end_profile_describes_itself() {
    let text = Profile::LOW_END.describe();
    assert!(text.contains("4 threads") && text.contains("5.0 GiB") && text.contains("off"));
}

/// The mask is really set on Windows: the process is held to one processor, reads it back, and is
/// let go (nextest runs each test in a process of its own, and the mask is put back for `cargo
/// test`, which does not).
#[cfg(windows)]
#[test]
fn the_process_is_held_to_the_processor_it_is_pinned_to() {
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetProcessAffinityMask, SetProcessAffinityMask,
    };
    // SAFETY: the pseudo-handle of the current process is valid, and the masks are plain integers.
    let mask = || unsafe {
        let (mut mine, mut system) = (0usize, 0usize);
        assert_ne!(
            GetProcessAffinityMask(GetCurrentProcess(), &mut mine, &mut system),
            0
        );
        mine
    };
    let before = mask();
    let allowed: Vec<usize> = (0..usize::BITS as usize)
        .filter(|&cpu| before >> cpu & 1 == 1)
        .collect();
    if allowed.len() < 2 {
        return; // a runner of one processor has nothing to cut
    }
    let pinned = pin(1);
    let now = mask();
    // SAFETY: as above, putting back what was read.
    unsafe {
        assert_ne!(SetProcessAffinityMask(GetCurrentProcess(), before), 0);
    }
    assert_eq!(pinned, Pinning::Pinned(vec![allowed[0]]));
    assert_eq!(now, 1usize << allowed[0]);
    assert_eq!(mask(), before);
}

#[test]
fn a_profile_is_low_end_when_it_has_no_more_threads_than_the_reference() {
    assert!(Profile::LOW_END.is_low_end());
    assert!(Profile::LOW_END.limited_to(big()).is_low_end());
    assert!(!big().is_low_end());
    let threads = |threads| Profile { threads, ..big() };
    assert!(threads(2).is_low_end() && threads(4).is_low_end());
    assert!(!threads(5).is_low_end());
    // Less memory alone is not the low end: it makes the start coarser, not slower.
    let little_memory = Profile {
        memory: Profile::LOW_END.memory,
        ..big()
    };
    assert!(!little_memory.is_low_end());
}

#[test]
fn a_crew_runs_every_piece_of_every_round_once_whatever_the_threads() {
    use std::sync::atomic::{AtomicU64, Ordering};
    for threads in [1, 2, 7, 64] {
        // Each round adds `job * piece` to its own slot, so a piece run twice, or not at all, or in
        // the wrong round, changes the sums.
        let slots: Vec<AtomicU64> = (0..300).map(|_| AtomicU64::new(0)).collect();
        with_crew(
            threads,
            |round: usize, piece: usize| {
                slots[round].fetch_add((round * piece) as u64 + 1, Ordering::Relaxed);
            },
            |crew| {
                assert_eq!(crew.threads(), threads);
                for round in 0..300 {
                    crew.run(round, round % 40);
                }
            },
        );
        for (round, slot) in slots.iter().enumerate() {
            let pieces = (round % 40) as u64;
            let want: u64 = (0..pieces).map(|p| round as u64 * p + 1).sum();
            assert_eq!(
                slot.load(Ordering::Relaxed),
                want,
                "{threads} threads, round {round}"
            );
        }
    }
}

#[test]
fn a_crew_raises_the_panic_of_a_piece_and_can_be_left() {
    let ran = std::panic::catch_unwind(|| {
        with_crew(
            4,
            |(): (), piece: usize| {
                assert!(piece != 5, "piece five");
            },
            |crew| crew.run((), 20),
        );
    });
    assert!(ran.is_err());
}

#[test]
fn with_cores_says_how_many_threads_the_machine_has_inside_it_and_puts_them_back() {
    let own = threads();
    let (bulk, workers) = (bulk_threads(), loader_workers());
    with_cores(1, || {
        assert_eq!((threads(), bulk_threads(), loader_workers()), (1, 1, 1));
    });
    with_cores(4, || {
        assert_eq!(threads(), 4.min(own));
        assert_eq!(bulk_threads(), bulk_threads_for(4.min(own)));
        assert_eq!(loader_workers(), loader_workers_for(4.min(own)));
        // Another thread sees it too: the scene thread and the loader's workers are other threads.
        std::thread::scope(|s| assert_eq!(s.spawn(threads).join().unwrap(), 4.min(own)));
    });
    // A caller that panics puts them back.
    let _ = std::panic::catch_unwind(|| with_cores(2, || panic!("inside")));
    assert_eq!(
        (threads(), bulk_threads(), loader_workers()),
        (own, bulk, workers)
    );
}

#[test]
fn the_pool_helpers_give_the_same_results_at_one_four_and_all_threads() {
    let items: Vec<u32> = (0..500).collect();
    let all = profile().threads.max(1);
    let run = |threads: usize| {
        let pieces = par_pieces(97, threads, uneven);
        let map = par_map(&items, 7, threads, |&n| uneven(n as usize % 9));
        let joined = par_map_joined(&items, 7, threads, |&n| uneven(n as usize % 9));
        let mut fill = vec![0u64; items.len()];
        par_fill(&mut fill, 7, threads, |i| uneven(i % 9));
        let mut chunks = vec![0u64; items.len()];
        par_chunks(&mut chunks, 11, threads, |from, part| {
            for (k, slot) in part.iter_mut().enumerate() {
                *slot = uneven((from + k) % 9);
            }
        });
        let folded: u64 = par_fold(
            97,
            threads,
            || 0u64,
            |sum, piece| {
                *sum = sum.wrapping_add(uneven(piece));
            },
        )
        .into_iter()
        .fold(0u64, u64::wrapping_add);
        (pieces, map, joined, fill, chunks, folded)
    };
    let one = run(1);
    for threads in thread_counts([4, all]) {
        assert_eq!(run(threads), one, "{threads} threads");
    }
}

#[test]
fn nested_par_calls_from_inside_a_pool_worker_finish_without_deadlock() {
    for threads in thread_counts([2, 4, profile().threads.max(2)]) {
        let outer: Vec<u32> = (0..64).collect();
        let got = par_map(&outer, 1, threads, |&n| {
            let inner: Vec<u32> = (0..8).map(|k| n * 8 + k).collect();
            par_map(&inner, 1, threads, |&m| m.wrapping_mul(3))
                .into_iter()
                .sum::<u32>()
        });
        let want: Vec<u32> = (0..64)
            .map(|n| (0..8).map(|k| (n * 8 + k) * 3).sum())
            .collect();
        assert_eq!(got, want, "{threads} threads");
    }
}

#[test]
fn a_panic_in_a_map_or_fold_piece_reaches_the_caller_and_the_pool_goes_on() {
    let map = std::panic::catch_unwind(|| {
        par_map_joined(&(0..100).collect::<Vec<_>>(), 1, 4, |&n| {
            assert_ne!(n, 57, "piece 57");
            n
        })
    });
    assert!(map.is_err());
    let fold = std::panic::catch_unwind(|| {
        par_fold(
            100,
            4,
            || 0u32,
            |sum, piece| {
                assert_ne!(piece, 57, "piece 57");
                *sum += piece as u32;
            },
        )
    });
    assert!(fold.is_err());
    let items: Vec<u32> = (0..64).collect();
    let got = par_map_joined(&items, 4, 4, |&n| n * 2);
    let want: Vec<u32> = items.iter().map(|&n| n * 2).collect();
    assert_eq!(got, want);
}

#[test]
fn no_thread_is_started_for_each_par_call_after_the_pool_is_made() {
    use std::collections::HashSet;
    use std::thread::ThreadId;

    let _ = par_pieces(4, 2, |n| n);
    let started = pool::workers_started();
    assert_eq!(started, profile().threads.saturating_sub(1));
    let seen = Mutex::new(HashSet::<ThreadId>::new());
    let note = || {
        seen.lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(std::thread::current().id());
    };
    let items: Vec<u32> = (0..97).collect();
    for round in 0..100usize {
        let _ = par_pieces(17, 4, |n| {
            note();
            n + round
        });
        let _ = par_map(&items, 5, 4, |&n| {
            note();
            n + round as u32
        });
        let _ = par_map_joined(&items, 5, 4, |&n| {
            note();
            n + round as u32
        });
        let mut filled = vec![0u32; items.len()];
        par_fill(&mut filled, 5, 4, |i| {
            note();
            i as u32 + round as u32
        });
        let _ = par_fold(
            17,
            4,
            || 0u32,
            |sum, piece| {
                note();
                *sum += piece as u32 + round as u32;
            },
        );
    }
    let seen = seen.into_inner().unwrap_or_else(|e| e.into_inner());
    assert_eq!(
        pool::workers_started(),
        started,
        "the pool spawned a thread"
    );
    assert!(
        seen.len() <= profile().threads.max(1),
        "pieces ran on {} threads, more than the profile's {}",
        seen.len(),
        profile().threads
    );
}

#[test]
fn it_is_loading_until_the_last_load_is_over() {
    let (one, two) = (loading(), loading());
    assert!(is_loading());
    drop(one);
    assert!(is_loading(), "one load is still going on");
    drop(two);
    assert!(!is_loading());
}

/// A heap of `mib` MiB.
fn heap(mib: u64, device_local: bool) -> Heap {
    Heap {
        bytes: mib * MIB,
        device_local,
    }
}

fn card_of(kind: CardKind, heaps: &[Heap]) -> Card {
    Card {
        name: "a card".to_string(),
        kind,
        heaps: heaps.to_vec(),
    }
}

#[test]
fn a_cards_memory_is_its_biggest_device_local_heap_and_the_bar_window_does_not_count_twice() {
    // A 4090 (24 GB) as NVIDIA's driver shows it: its memory, the PC's, and the 246 MiB window
    // that the processor sees.
    let nvidia = card_of(
        CardKind::Discrete,
        &[heap(24564, true), heap(48000, false), heap(246, true)],
    );
    assert_eq!(nvidia.dedicated_bytes(), Some(24564 * MIB));
    assert_eq!(nvidia.video_memory(), Some(24 * GIB));
    // An 8 GB AMD card without resizable BAR: the window is carved out of the card's memory.
    let amd = card_of(
        CardKind::Discrete,
        &[heap(7920, true), heap(16000, false), heap(256, true)],
    );
    assert_eq!(amd.video_memory(), Some(8 * GIB));
    // Cards report a little under their size: a threshold at the size is not missed.
    for (mib, gib) in [
        (4044, 4),
        (4096, 4),
        (6009, 6),
        (8188, 8),
        (11_264, 11),
        (12_282, 12),
        (16_311, 16),
    ] {
        let card = card_of(CardKind::Discrete, &[heap(mib, true)]);
        assert_eq!(card.video_memory(), Some(gib * GIB), "{mib} MiB");
    }
}

#[test]
fn a_card_that_shares_the_pcs_memory_or_does_not_say_is_not_known() {
    // An integrated GPU: its device-local heap is the PC's memory. llvmpipe the same.
    for kind in [CardKind::Integrated, CardKind::Software, CardKind::Other] {
        let card = card_of(kind, &[heap(16_000, true), heap(16_000, false)]);
        assert_eq!(card.video_memory(), None, "{kind:?}");
        assert!(card.describe().contains("not known"), "{}", card.describe());
    }
    for heaps in [&[][..], &[heap(8000, false)], &[heap(0, true)]] {
        assert_eq!(card_of(CardKind::Discrete, heaps).video_memory(), None);
    }
}

#[test]
fn of_two_cards_only_the_one_reported_counts_and_nothing_adds_them_up() {
    let big = card_of(CardKind::Discrete, &[heap(24564, true)]);
    let small = card_of(CardKind::Discrete, &[heap(8188, true)]);
    let slot = card::Slot::new();
    let (first, second) = (slot.expect(), slot.expect());
    first.report(Some(small.clone()));
    second.report(Some(big));
    assert_eq!(slot.get(), Some(&small));
    assert_eq!(slot.get().and_then(Card::video_memory), Some(8 * GIB));
}

#[test]
fn a_card_that_was_never_asked_for_or_never_told_is_not_known_and_nothing_hangs() {
    assert_eq!(card::Slot::new().get(), None);
    let slot = card::Slot::new();
    drop(slot.expect());
    assert_eq!(slot.get(), None);
    // The profile waits for a report that comes from another thread.
    let slot = card::Slot::new();
    let report = slot.expect();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            report.report(Some(card_of(CardKind::Discrete, &[heap(8188, true)])));
        });
        assert_eq!(slot.get().and_then(Card::video_memory), Some(8 * GIB));
    });
}

#[test]
fn flags_and_the_low_end_only_lower_the_cards_memory() {
    let card = Some(24 * GIB);
    let held = |video_memory| Profile {
        video_memory,
        ..big()
    };
    // No flag: the card's. A flag under it lowers, one over it does not raise.
    assert_eq!(held(None).with_card(card).video_memory, card);
    assert_eq!(
        held(Some(4 * GIB)).with_card(card).video_memory,
        Some(4 * GIB)
    );
    assert_eq!(held(Some(64 * GIB)).with_card(card).video_memory, card);
    assert_eq!(Profile::LOW_END.with_card(card).video_memory, Some(4 * GIB));
    // A card smaller than the low end's stays itself.
    assert_eq!(
        Profile::LOW_END.with_card(Some(2 * GIB)).video_memory,
        Some(2 * GIB)
    );
    // No card: what the flag says, as before.
    assert_eq!(
        held(Some(6 * GIB)).with_card(None).video_memory,
        Some(6 * GIB)
    );
    assert_eq!(held(None).with_card(None).video_memory, None);
}
