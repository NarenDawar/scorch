// call: main
// expect: #and res = 15
// expect: #andoff res = 0
// expect: #or res = 4

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

export fn main() {
    score("#and", "res") = sum_if(5, true);
    score("#andoff", "res") = sum_if(5, false);
    score("#or", "res") = or_steps(3);
}

fn sum_if(n: int, ok: bool) -> int {
    var total = 0;
    var i = 1;
    while i <= n && ok {
        total += i;
        i += 1;
    }
    return total;
}

// i runs 0 -> 4: the first four iterations satisfy i < 3 || keep, and the
// fourth makes i > 3, clears keep, and then both sides are false.
fn or_steps(n: int) -> int {
    var steps = 0;
    var i = 0;
    var keep = true;
    while i < n || keep {
        i += 1;
        steps += 1;
        if i > n {
            keep = false;
        }
    }
    return steps;
}
