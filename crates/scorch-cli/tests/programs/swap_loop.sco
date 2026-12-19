// call: main
// expect: #swap res = 10
// expect: #rot res = 312

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

export fn main() {
    score("#swap", "res") = swap(5);
    score("#rot", "res") = rotate(5);
}

fn swap(n: int) -> int {
    var a = 0;
    var b = 1;
    var i = 0;
    while i < n {
        let t = a;
        a = b;
        b = t;
        i += 1;
    }
    return a * 10 + b;
}

fn rotate(n: int) -> int {
    var a = 1;
    var b = 2;
    var c = 3;
    var i = 0;
    while i < n {
        let t = a;
        a = b;
        b = c;
        c = t;
        i += 1;
    }
    return a * 100 + b * 10 + c;
}
