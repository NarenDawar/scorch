// call: main
// expect: #sum res = 67

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

var a: [int; 6];

export fn main() {
    score("#sum", "res") = rec(3);
}

fn rec(n: int) -> int {
    a[n] = n * 10;
    if n <= 0 {
        a[0] = 7;
        return a[0];
    }
    let r = rec(n - 1);
    return r + a[n];
}
