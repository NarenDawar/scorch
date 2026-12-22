// call: main
// limit: 200000
// expect: #fib res = 610

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

export fn main() {
    score("#fib", "res") = fib(15);
}

fn fib(n: int) -> int {
    if n <= 1 {
        return n;
    }
    return fib(n - 1) + fib(n - 2);
}
