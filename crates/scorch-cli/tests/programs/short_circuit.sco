// call: main
// expect: #a res = 0
// expect: #b res = 1
// expect: #c res = 1
// expect: #d res = 1
// expect: #cnt res = 2

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

export fn main() {
    score("#cnt", "res") = 0;
    let a = false && bump();
    let b = true || bump();
    let c = true && bump();
    let d = false || bump();
    if a {
        score("#a", "res") = 1;
    } else {
        score("#a", "res") = 0;
    }
    if b {
        score("#b", "res") = 1;
    } else {
        score("#b", "res") = 0;
    }
    if c {
        score("#c", "res") = 1;
    } else {
        score("#c", "res") = 0;
    }
    if d {
        score("#d", "res") = 1;
    } else {
        score("#d", "res") = 0;
    }
}

fn bump() -> bool {
    score("#cnt", "res") += 1;
    return true;
}
