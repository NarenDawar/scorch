//! Plays `examples/arena` on the real server. Nobody is logged in there, so a tagged
//! villager stands in for the player: the game only asks whether a fighter is alive.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use scorch_cli::{OptLevel, compile_dir};
use scorch_mc::server::McServer;
use scorch_mc::tools_dir;

const PACK: &str = "scorch_e2e_arena";
const AT: &str = "execute positioned 200 -60 200 run";

struct Game(McServer);

impl Game {
    fn cmd(&mut self, command: &str) -> String {
        self.0.cmd(command).expect("rcon")
    }

    fn time(&mut self) -> i64 {
        let reply = self.cmd("time query gametime");
        let digits: String = reply.chars().filter(char::is_ascii_digit).collect();
        digits.parse().unwrap_or_else(|_| panic!("no time in `{reply}`"))
    }

    /// Runs exactly `ticks` ticks of the frozen game.
    fn step(&mut self, ticks: i64) {
        let end = self.time() + ticks;
        self.cmd(&format!("tick step {ticks}"));
        let deadline = Instant::now() + Duration::from_secs(20);
        while self.time() < end {
            assert!(Instant::now() < deadline, "the game did not step");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// One of the game's state variables.
    fn state(&mut self, name: &str) -> i32 {
        self.0
            .get_score(&format!("$a.{name}.0"), "__arena")
            .expect("rcon")
            .unwrap_or_else(|| panic!("no state `{name}`"))
    }

    fn count(&mut self, selector: &str) -> i32 {
        self.cmd(&format!(
            "execute store result score #count arena if entity @e[{selector}]"
        ));
        self.0.get_score("#count", "arena").expect("rcon").expect("count")
    }

    fn bossbar(&mut self, what: &str) -> String {
        self.cmd(&format!("bossbar get arena:wave {what}"))
    }

    fn start(&mut self) {
        self.cmd(&format!("{AT} function arena:start"));
        self.cmd(&format!(
            "{AT} summon minecraft:villager ~ ~ ~ {{Tags:['arena.fighter'],NoAI:1b,Invulnerable:1b}}"
        ));
        assert_eq!(self.state("phase"), 1, "countdown");
    }

    /// Steps from the start of a countdown until the wave has begun.
    fn begin_wave(&mut self, n: i32) {
        self.step(99);
        assert_eq!((self.state("phase"), self.state("wave")), (1, n - 1));
        self.step(1);
        assert_eq!((self.state("phase"), self.state("wave")), (2, n));
    }

    fn assert_cleaned_up(&mut self) {
        assert_eq!(self.state("phase"), 0);
        assert_eq!(self.count("tag=arena.fighter"), 0);
        assert_eq!(self.count("type=marker"), 0);
        assert!(self.cmd("bossbar list").contains("no custom bossbars"));
        self.step(1);
        assert_eq!(self.count("tag=arena.mob"), 0);
        self.cmd("kill @e[type=villager]");
    }
}

#[test]
#[ignore]
fn arena_can_be_won_and_lost() {
    let root: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let (pack, _) = compile_dir(&root.join("examples/arena"), "arena", OptLevel::O2).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    pack.write_to(tmp.path()).unwrap();

    let mut game = Game(McServer::start(&tools_dir()).expect("start server"));
    game.cmd("scoreboard objectives remove __arena");
    game.cmd("scoreboard objectives remove arena");
    game.cmd("bossbar remove arena:wave");
    game.0.install_pack(tmp.path(), PACK).unwrap();
    let log = fs::read_to_string(tools_dir().join("server/logs/latest.log")).unwrap();
    let errors: Vec<&str> = log
        .lines()
        .skip_while(|l| !l.contains("Failed to load function arena:"))
        .take(12)
        .collect();
    assert!(errors.is_empty(), "{}", errors.join("\n"));

    game.cmd("forceload add 180 180 220 220");

    // The game only parses a macro line when it runs, and says nothing if that fails.
    let mut macro_lines = 0;
    for (path, text) in &pack.files {
        for line in text.lines().filter_map(|line| line.strip_prefix('$')) {
            let mut line = line.to_string();
            for k in 0..9 {
                line = line.replace(&format!("$(v{k})"), "5");
            }
            let reply = game.cmd(&line);
            assert!(!reply.contains("[HERE]"), "{}: {line}\n{reply}", path.display());
            macro_lines += 1;
        }
    }
    assert!(macro_lines >= 15, "only {macro_lines} macro lines");
    // Some of them wrote to the arena's tables; loading the pack restores those.
    game.0.reload().unwrap();
    game.cmd("kill @e[type=!player]");
    game.cmd("tick rate 1000");
    game.cmd("tick freeze");
    game.step(20);

    game.start();
    // A second start must not disturb a running game.
    game.step(50);
    game.cmd(&format!("{AT} function arena:start"));
    assert_eq!(game.state("timer"), 50);
    game.step(49);
    assert!(game.bossbar("value").contains(" 1"), "{}", game.bossbar("value"));
    game.step(1);

    for n in 1..=10 {
        if n > 1 {
            game.begin_wave(n);
        }
        let total = game.state("total");
        assert!((1..=48).contains(&total), "wave {n}: {total} mobs");
        game.step(1);
        assert_eq!(game.count("tag=arena.mob"), 1, "wave {n}: the first mob");
        let on_ring = game.count("tag=arena.mob,x=200.5,y=-60,z=200.5,distance=11..14");
        let mob = game.cmd("data get entity @e[tag=arena.mob,limit=1] Pos");
        assert_eq!(on_ring, 1, "wave {n}: {mob}");
        game.step(i64::from(total - 1) * 8);
        let kinds = ["husk", "skeleton", "vindicator", "ravager"]
            .map(|kind| game.count(&format!("tag=arena.mob,type={kind}")));
        println!("wave {n}: {kinds:?} of {total}");
        assert_eq!(kinds.iter().sum::<i32>(), total, "wave {n}: {kinds:?}");
        assert_eq!(kinds[3], i32::from(n % 5 == 0), "wave {n}: ravagers");
        assert!(n >= 4 || kinds[2] == 0, "wave {n}: vindicators too early");
        if kinds[0] > 0 {
            let hp = game.cmd("data get entity @e[type=husk,tag=arena.mob,limit=1] Health");
            assert!(hp.contains(&format!(" {}.0f", 14 + n * 2)), "wave {n}: {hp}");
        }
        assert!(game.bossbar("max").contains(&format!(" {total}")));
        assert_eq!(game.state("phase"), 2);

        // Two left: still fighting, and they glow.
        if total > 2 {
            game.cmd(&format!("kill @e[tag=arena.mob,limit={}]", total - 2));
            game.step(1);
            assert_eq!(game.state("phase"), 2);
            assert!(game.bossbar("value").contains(" 2"));
            let glow = game.cmd("data get entity @e[tag=arena.mob,limit=1] active_effects");
            assert!(glow.contains("glowing"), "{glow}");
        }
        game.cmd("kill @e[tag=arena.mob]");
        if n < 10 {
            game.step(1);
            assert_eq!(game.state("phase"), 1, "wave {n} cleared");
            assert!(game.bossbar("max").contains(" 100"));
            assert_eq!(game.0.get_score("#best", "arena").unwrap(), Some(n));
        }
    }
    game.step(1);
    assert_eq!(game.0.get_score("#best", "arena").unwrap(), Some(10));
    game.assert_cleaned_up();

    // Losing in the middle of a wave.
    game.cmd("forceload add 180 180 220 220");
    game.start();
    game.begin_wave(1);
    game.step(10);
    assert!(game.count("tag=arena.mob") > 0);
    game.cmd("kill @e[tag=arena.fighter]");
    game.step(1);
    game.assert_cleaned_up();

    game.cmd("forceload remove all");
    game.cmd("tick unfreeze");
    game.cmd("tick rate 20");
    game.0.stop().unwrap();
    fs::remove_dir_all(tools_dir().join("server/world/datapacks").join(PACK)).unwrap();
}
