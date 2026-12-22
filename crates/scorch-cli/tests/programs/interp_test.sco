// stub: score #k res matches 3 = true
// call: main
// expect: #r res = 1

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

export fn main() {
    run "scoreboard players set #k res 3";
    let n = score("#k", "res");
    if test("score #k res matches {n}") {
        score("#r", "res") = 1;
    } else {
        score("#r", "res") = 2;
    }
}
