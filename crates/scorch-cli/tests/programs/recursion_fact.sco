// call: main
// expect: #fact res = 3628800

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

export fn main() {
    score("#fact", "res") = fact(10);
}

fn fact(n: int) -> int {
    if n <= 0 {
        return 1;
    }
    return n * fact(n - 1);
}
