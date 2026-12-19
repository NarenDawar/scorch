// call: main
// expect: #excl res = 10
// expect: #incl res = 15
// expect: #empty res = 0
// expect: #inctoo res = 0

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

export fn main() {
    score("#excl", "res") = sum_excl(5);
    score("#incl", "res") = sum_incl(5);
    score("#empty", "res") = sum_excl(0);
    score("#inctoo", "res") = sum_incl(-1);
}

fn sum_excl(n: int) -> int {
    var total = 0;
    for i in 0..n {
        total += i;
    }
    return total;
}

fn sum_incl(n: int) -> int {
    var total = 0;
    for i in 0..=n {
        total += i;
    }
    return total;
}
