// call: main
// expect: #total res = 10
// expect: #prod res = 24

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

export fn main() {
    var total = 0;
    var prod = 1;
    for i in 0..4 {
        total += sum_to(i);
        prod *= i + 1;
    }
    score("#total", "res") = total;
    score("#prod", "res") = prod;
}

fn sum_to(n: int) -> int {
    if n <= 0 {
        return 0;
    }
    return n + sum_to(n - 1);
}
