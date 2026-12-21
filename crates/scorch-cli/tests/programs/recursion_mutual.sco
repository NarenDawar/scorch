// call: main
// expect: #even res = 0
// expect: #odd res = 1

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

export fn main() {
    score("#even", "res") = is_even(21);
    score("#odd", "res") = is_odd(21);
}

fn is_even(n: int) -> int {
    if n == 0 {
        return 1;
    }
    return is_odd(n - 1);
}

fn is_odd(n: int) -> int {
    if n == 0 {
        return 0;
    }
    return is_even(n - 1);
}
