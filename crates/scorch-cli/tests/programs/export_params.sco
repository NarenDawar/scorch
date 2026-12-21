// set: $add.arg0 __t = 30
// set: $add.arg1 __t = 12
// call: add
// check: $add.ret __t = 42
// set: $add.arg0 __t = -5
// set: $add.arg1 __t = 7
// call: add
// check: $add.ret __t = 2
// call: main
// expect: #out res = 1007

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

export fn add(a: int, b: int) -> int {
    return a * 1 + b;
}

export fn main() {
    score("#out", "res") = add(1000, 7);
}
