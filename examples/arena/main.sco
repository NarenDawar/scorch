// Wave arena: survive ten waves of mobs around the spot where you started.
//
// Build with `--ns arena`. Start with `/function arena:start` or `/trigger arena.play`,
// give up with `/function arena:stop`.

const RING: int = 16; // spawn points around the center
const KINDS: int = 4;
const LAST_WAVE: int = 10;
const MAX_MOBS: int = 48;

const IDLE: int = 0;
const COUNTDOWN: int = 1;
const FIGHT: int = 2;

const PAUSE: int = 100; // ticks before each wave
const SPAWN_GAP: int = 8; // ticks between two mobs

const HUSK: int = 0;
const SKELETON: int = 1;
const VINDICATOR: int = 2;
const RAVAGER: int = 3;

// The game's state. Scorch has no global variables, so each is a one-element array.
var phase: [int; 1];
var timer: [int; 1];
var wave: [int; 1];
var spawned: [int; 1]; // how much of the queue has been spawned
var total: [int; 1]; // length of the queue

var queue: [int; MAX_MOBS]; // the kinds of mobs in this wave
var ring_x: [int; RING];
var ring_z: [int; RING];
var price: [int; KINDS]; // how much of a wave's budget a mob uses up
var first_wave: [int; KINDS];

#[load]
fn load() {
    run "scoreboard objectives add arena dummy";
    run "scoreboard objectives add arena.kills minecraft.custom:minecraft.mob_kills {text:'Arena kills',color:'gold'}";
    run "scoreboard objectives add arena.deaths deathCount";
    run "scoreboard objectives add arena.play trigger";

    price[HUSK] = 1;
    price[SKELETON] = 2;
    price[VINDICATOR] = 3;
    price[RAVAGER] = 8;
    first_wave[HUSK] = 1;
    first_wave[SKELETON] = 2;
    first_wave[VINDICATOR] = 4;
    first_wave[RAVAGER] = 5;

    // A circle of radius 12, built from one eighth of it.
    set_ring(0, 12, 0);
    set_ring(1, 11, 5);
    set_ring(2, 8, 8);
    set_ring(3, 5, 11);
}

// Sets one point and the three that follow from turning it by 90 degrees.
fn set_ring(i: int, x: int, z: int) {
    ring_x[i] = x;
    ring_z[i] = z;
    ring_x[i + 4] = -z;
    ring_z[i + 4] = x;
    ring_x[i + 8] = -x;
    ring_z[i + 8] = -z;
    ring_x[i + 12] = z;
    ring_z[i + 12] = -x;
}

fn random(n: int) -> int {
    run "execute store result score #random arena run random value 0..1073741823";
    return score("#random", "arena") % n;
}

// Run this as a player: the arena is centered on them and everybody near joins.
export fn start() {
    if phase[0] != IDLE {
        run "tellraw @s {text:'A fight is already going on.',color:'red'}";
        return;
    }
    run "kill @e[type=minecraft:marker,tag=arena.center]";
    run "summon minecraft:marker ~ ~ ~ {Tags:['arena.center']}";
    run "forceload add ~-16 ~-16 ~16 ~16";
    run "tag @e remove arena.fighter";
    run "tag @a[distance=..16,gamemode=!spectator] add arena.fighter";
    run "scoreboard players reset * arena.kills";
    run "scoreboard players set @a[tag=arena.fighter] arena.kills 0";
    run "scoreboard players reset * arena.deaths";
    run "scoreboard players reset * arena.play"; // no trigger during the fight
    run "scoreboard objectives setdisplay sidebar arena.kills";
    run "bossbar add arena:wave {text:'Arena'}";
    run "bossbar set arena:wave color red";
    wave[0] = 0;
    start_countdown();
}

export fn stop() {
    if phase[0] == IDLE {
        return;
    }
    phase[0] = IDLE;
    // Far below the world nobody sees them die or finds their drops.
    run "execute as @e[tag=arena.mob] at @s run tp @s ~ -1000 ~";
    run "kill @e[tag=arena.mob]";
    run "bossbar remove arena:wave";
    run "scoreboard objectives setdisplay sidebar";
    run "execute at @e[type=minecraft:marker,tag=arena.center] run forceload remove ~-16 ~-16 ~16 ~16";
    run "kill @e[type=minecraft:marker,tag=arena.center]";
    run "tag @e remove arena.fighter";
}

#[tick]
fn tick() {
    if phase[0] == IDLE {
        run "scoreboard players enable @a arena.play";
        run "execute as @a[scores={arena.play=1..},limit=1] at @s run function arena:start";
        run "scoreboard players set @a[scores={arena.play=1..}] arena.play 0";
        return;
    }
    drop_out_fighters();
    if !test("entity @e[tag=arena.fighter]") {
        lose();
        return;
    }
    if phase[0] == COUNTDOWN {
        count_down();
    } else {
        fight();
    }
}

// A fighter is out after dying or going too far away.
fn drop_out_fighters() {
    run "tag @a[tag=arena.fighter,scores={arena.deaths=1..}] remove arena.fighter";
    run "tag @a[tag=arena.fighter] add arena.away";
    run "execute at @e[type=minecraft:marker,tag=arena.center] run tag @a[distance=..40] remove arena.away";
    if test("entity @a[tag=arena.away]") {
        run "title @a[tag=arena.away] actionbar {text:'You left the arena.',color:'red'}";
        run "tag @a[tag=arena.away] remove arena.fighter";
        run "tag @a[tag=arena.away] remove arena.away";
    }
}

fn start_countdown() {
    phase[0] = COUNTDOWN;
    timer[0] = PAUSE;
    let next = wave[0] + 1;
    run "bossbar set arena:wave max {PAUSE}";
    run "bossbar set arena:wave players @a[tag=arena.fighter]";
    run "bossbar set arena:wave name {text:'Wave {next} is coming'}";
}

fn count_down() {
    timer[0] -= 1;
    let left = timer[0];
    run "execute store result bossbar arena:wave value run scoreboard players get $a.timer.0 __arena";
    if left <= 60 && left % 20 == 0 {
        let seconds = left / 20;
        if seconds > 0 {
            run "title @a[tag=arena.fighter] times 0 20 5";
            run "title @a[tag=arena.fighter] title {text:'{seconds}',color:'gold'}";
            run "execute as @a[tag=arena.fighter] at @s run playsound minecraft:block.note_block.hat master @s";
        } else {
            start_wave();
        }
    }
}

fn start_wave() {
    wave[0] += 1;
    fill_queue(wave[0]);
    phase[0] = FIGHT;
    timer[0] = 0;
    spawned[0] = 0;
    let n = wave[0];
    let mobs = total[0];
    run "bossbar set arena:wave name {text:'Wave {n} of {LAST_WAVE}'}";
    run "bossbar set arena:wave max {mobs}";
    run "title @a[tag=arena.fighter] title {text:'Wave {n}',color:'red'}";
    run "execute as @a[tag=arena.fighter] at @s run playsound minecraft:event.raid.horn master @s ~ ~ ~ 64";
}

// Buys random mobs until the wave's budget is spent.
fn fill_queue(n: int) {
    run "execute store result score #fighters arena if entity @e[tag=arena.fighter]";
    var budget = 3 + n * 2 + score("#fighters", "arena") * 2;
    var count = 0;
    if n % 5 == 0 {
        queue[0] = RAVAGER;
        budget -= price[RAVAGER];
        count = 1;
    }
    while budget > 0 && count < MAX_MOBS {
        var kind = random(RAVAGER);
        if first_wave[kind] > n || price[kind] > budget {
            kind = HUSK;
        }
        queue[count] = kind;
        budget -= price[kind];
        count += 1;
    }
    total[0] = count;
}

fn fight() {
    if spawned[0] < total[0] {
        timer[0] -= 1;
        if timer[0] <= 0 {
            timer[0] = SPAWN_GAP;
            spawn(queue[spawned[0]], wave[0]);
            spawned[0] += 1;
        }
    }
    run "execute store result score #alive arena if entity @e[tag=arena.mob]";
    let left = score("#alive", "arena") + total[0] - spawned[0];
    score("#left", "arena") = left;
    run "execute store result bossbar arena:wave value run scoreboard players get #left arena";
    if left == 0 {
        clear_wave();
    } else if left <= 3 {
        run "effect give @e[tag=arena.mob] minecraft:glowing 2 0 true";
    }
}

fn spawn(kind: int, n: int) {
    let at = random(RING);
    let x = ring_x[at];
    let z = ring_z[at];
    let hp = 14 + n * 2;
    run "execute at @e[type=minecraft:marker,tag=arena.center] positioned ~{x} ~ ~{z} positioned over motion_blocking_no_leaves run summon minecraft:marker ~ ~ ~ {Tags:['arena.spawn']}";
    if kind == HUSK {
        run "execute at @e[type=minecraft:marker,tag=arena.spawn] run summon minecraft:husk ~ ~ ~ {Tags:['arena.mob'],PersistenceRequired:1b,Health:{hp}f,attributes:[{id:'minecraft:max_health',base:{hp}},{id:'minecraft:follow_range',base:48}]}";
    } else if kind == SKELETON {
        run "execute at @e[type=minecraft:marker,tag=arena.spawn] run summon minecraft:skeleton ~ ~ ~ {Tags:['arena.mob'],PersistenceRequired:1b,Health:{hp}f,attributes:[{id:'minecraft:max_health',base:{hp}},{id:'minecraft:follow_range',base:48}],equipment:{mainhand:{id:'minecraft:bow'},head:{id:'minecraft:iron_helmet'}},drop_chances:{head:0f}}";
    } else if kind == VINDICATOR {
        run "execute at @e[type=minecraft:marker,tag=arena.spawn] run summon minecraft:vindicator ~ ~ ~ {Tags:['arena.mob'],PersistenceRequired:1b,Health:{hp}f,attributes:[{id:'minecraft:max_health',base:{hp}},{id:'minecraft:follow_range',base:48}],equipment:{mainhand:{id:'minecraft:iron_axe'}}}";
    } else {
        run "execute at @e[type=minecraft:marker,tag=arena.spawn] run summon minecraft:ravager ~ ~ ~ {Tags:['arena.mob'],PersistenceRequired:1b,attributes:[{id:'minecraft:follow_range',base:48}]}";
    }
    run "execute at @e[type=minecraft:marker,tag=arena.spawn] run particle minecraft:poof ~ ~1 ~ 0.3 0.5 0.3 0.02 20";
    run "kill @e[type=minecraft:marker,tag=arena.spawn]";
}

fn clear_wave() {
    let n = wave[0];
    let xp = 20 + n * 10;
    run "experience add @a[tag=arena.fighter] {xp} points";
    run "effect give @a[tag=arena.fighter] minecraft:regeneration 5 2";
    let food = 2 + n / 2;
    run "give @a[tag=arena.fighter] minecraft:cooked_beef {food}";
    if n % 5 == 0 {
        run "give @a[tag=arena.fighter] minecraft:golden_apple 2";
    }
    remember_best(n);
    if n >= LAST_WAVE {
        run "title @a[tag=arena.fighter] title {text:'Victory!',color:'gold'}";
        run "execute as @a[tag=arena.fighter] at @s run playsound minecraft:ui.toast.challenge_complete master @s";
        run "give @a[tag=arena.fighter] minecraft:diamond 5";
        stop();
        return;
    }
    run "title @a[tag=arena.fighter] title {text:'Wave cleared',color:'green'}";
    start_countdown();
}

fn lose() {
    let cleared = wave[0] - 1;
    if phase[0] == COUNTDOWN {
        run "tellraw @a {text:'The arena is empty. The fight is over.',color:'red'}";
    } else {
        run "tellraw @a {text:'The arena fell. Waves cleared: {cleared}',color:'red'}";
    }
    stop();
}

fn remember_best(n: int) {
    if n > score("#best", "arena") {
        score("#best", "arena") = n;
        run "tellraw @a {text:'New arena record: wave {n}',color:'gold'}";
    }
}
