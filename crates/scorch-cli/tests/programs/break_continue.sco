// call: main
// expect: #brk res = 15
// expect: #cont res = 20
// expect: #nested res = 10

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

export fn main() {
    score("#brk", "res") = sum_until(10, 6);
    score("#cont", "res") = sum_evens(10);
    score("#nested", "res") = nested_break();
}

fn sum_until(n: int, stop: int) -> int {
    var total = 0;
    for i in 0..n {
        if i == stop {
            break;
        }
        total += i;
    }
    return total;
}

fn sum_evens(n: int) -> int {
    var total = 0;
    for i in 0..n {
        if i % 2 == 1 {
            continue;
        }
        total += i;
    }
    return total;
}

fn nested_break() -> int {
    var total = 0;
    var i = 0;
    while i < 5 {
        var j = 0;
        while j < 5 {
            if j == 2 {
                break;
            }
            total += 1;
            j += 1;
        }
        i += 1;
    }
    return total;
}
