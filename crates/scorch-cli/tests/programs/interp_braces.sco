// call: main
// expect: #ok res = 1

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

export fn main() {
    run "tellraw @a {\"text\":\"hi\"}";
    run "data merge storage t:x {Count:1b}";
    score("#ok", "res") = 1;
}
