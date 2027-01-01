import os, re, subprocess, time

REPO = "~/.t3/worktrees/bhayanakvoxel/t3-19df4b6e-074b209e66f47784"
TREE = "~/.cache/bvx-bisect-673"
OUT = "/tmp/icarus/ground-bisect"
TESTS = {
    "exposed_voxel": "planet::tests::an_exposed_voxel_is_what_the_pyramid_makes_of_its_eight_finer_voxels_but_for_a_few",
    "rock_bands": "planet::tests::bands_tests::the_rock_bands_follow_the_steps_on_a_canyon_wall_and_a_badlands_slope",
    "river_cliffs": "planet::tests::river_tests::the_ground_and_the_water_have_no_cliff_across_the_whole_reach_of_a_river",
    "centreline_wet": "rivers::tests::the_centreline_of_a_river_is_wet_except_at_a_fall",
    "continuous": "rivers::tests::the_ground_and_the_water_are_continuous_along_across_and_between_texels_and_faces",
    "texel_biome": "world_map::tests::a_texel_has_the_biome_its_family_and_climate_choose_and_the_climate_follows_latitude",
    "presets": "world_map::tests::the_presets_steepen_the_land_and_stay_the_same_map_otherwise",
}


def git(*args):
    return subprocess.run(["git", "-C", REPO, *args], check=True, capture_output=True, text=True).stdout


def wait_memory():
    while True:
        mem = next(l for l in open("/proc/meminfo") if l.startswith("MemAvailable"))
        if int(mem.split()[1]) >= 8 * 1024 * 1024:
            return
        time.sleep(60)


commits = git("log", "--first-parent", "--reverse", "--since=2026-12-15", "--format=%h", "origin/main").split()
cache = {}


def run(index):
    if index in cache:
        return cache[index]
    commit = commits[index]
    subprocess.run(["git", "-C", TREE, "checkout", "-q", "--detach", commit], check=True)
    wait_memory()
    command = [os.path.expanduser("~/.local/bin/bvx-run"), "cargo", "test", "--release", "-p", "planet-gen",
               "--lib", "--", "--exact", "--test-threads=3", *TESTS.values()]
    env = dict(os.environ, CARGO_TARGET_DIR=REPO + "/target")
    started = time.time()
    done = subprocess.run(command, cwd=TREE, env=env, capture_output=True, text=True)
    text = done.stdout + done.stderr
    open(f"{OUT}/{commit}.log", "w").write(text)
    result = {}
    for short, name in TESTS.items():
        found = re.search(rf"^test {re.escape(name)} \.\.\. (ok|FAILED)", text, re.M)
        result[short] = found.group(1) if found else "absent"
    if "running " not in text:
        result = {short: "no-build" for short in TESTS}
    cache[index] = result
    print(f"[{index}] {commit} {time.time() - started:.0f}s {result}", flush=True)
    return result


os.makedirs(OUT, exist_ok=True)
if not os.path.exists(TREE):
    git("worktree", "add", "--detach", TREE, commits[0])
print(f"{len(commits)} merges, {commits[0]} to {commits[-1]}", flush=True)
run(len(commits) - 1)
run(0)
for short in TESTS:
    low, high = 0, len(commits) - 1
    if run(low)[short] == "FAILED":
        print(f"RESULT {short}: already failed at {commits[0]}", flush=True)
        continue
    while high - low > 1:
        middle = (low + high) // 2
        if run(middle)[short] == "FAILED":
            high = middle
        else:
            low = middle
    print(f"RESULT {short}: first fails at {commits[high]} (before it {commits[low]}: {run(low)[short]}) "
          + git("log", "-1", "--format=%s", commits[high]).strip(), flush=True)
print("DONE", flush=True)
