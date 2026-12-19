// call: main
// expect: #sum res = 55
// expect: #count res = 5

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

export fn main() {
    score("#sum", "res") = sum_to(10);
    score("#count", "res") = countdown(5);
}

fn sum_to(n: int) -> int {
    var total = 0;
    var i = 1;
    while i <= n {
        total += i;
        i += 1;
    }
    return total;
}

fn countdown(n: int) -> int {
    var steps = 0;
    var i = n;
    while i > 0 {
        i -= 1;
        steps += 1;
    }
    return steps;
}
