// call: main
// expect: #out res = 11
// limit: 100000

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

export fn main() {
    score("#out", "res") = tri(4);
}

// Loop variables `s` and `i` stay live across the recursive call.
fn tri(n: int) -> int {
    if n <= 0 {
        return 0;
    }
    var s = 0;
    for i in 0..n {
        s += tri(i) + i;
    }
    return s;
}
