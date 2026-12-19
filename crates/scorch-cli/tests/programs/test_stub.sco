// stub: entity @s[tag=boss] = true
// stub: entity @s[tag=minion] = false
// call: main
// expect: #t res = 1
// expect: #f res = 0

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

export fn main() {
    let a = test("entity @s[tag=boss]");
    let b = test("entity @s[tag=minion]");
    if a {
        score("#t", "res") = 1;
    } else {
        score("#t", "res") = 0;
    }
    if b {
        score("#f", "res") = 1;
    } else {
        score("#f", "res") = 0;
    }
}
