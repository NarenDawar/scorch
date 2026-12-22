// Values stepped along with a loop variable, indexes reused after the loop, and a
// function that calls itself twice.
// limit: 5000
// call: main
// expect: #mul res = 44
// expect: #wrap res = 1705032709
// expect: #down res = -168
// expect: #shift res = 80120
// expect: #full res = 67900
// expect: #none res = 67900
// expect: #twice res = 5

var a: [int; 6];

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

fn insert(n: int, key: int) {
    var j = n - 1;
    while j >= 0 && a[j] > key {
        a[j + 1] = a[j];
        j -= 1;
    }
    a[j + 1] = key;
}

fn hash() -> int {
    var h = 0;
    for i in 0..5 {
        h = h * 10 + a[i];
    }
    return h;
}

fn twice(n: int, a: int) -> int {
    if n <= 1 {
        return n + a;
    }
    let x = twice(n - 1, a);
    let y = twice(n - 2, x);
    return y - x;
}

export fn main() {
    let n = max(4, score("#unset", "res"));
    var mul = 0;
    for i in 0..n * 2 {
        mul += i * 3 - 5;
    }
    score("#mul", "res") = mul;
    var wrap = 5;
    for i in 0..n {
        wrap += i * 1000000000;
    }
    score("#wrap", "res") = wrap;
    var down = 0;
    var k = n * 5;
    while k > 0 {
        down += 12 - k * 4;
        if down < -150 {
            break;
        }
        k -= 3;
    }
    score("#down", "res") = down;
    insert(0, 9);
    insert(1, 7);
    insert(2, 12);
    insert(3, 10);
    score("#shift", "res") = hash();
    insert(4, 8);
    insert(4, 6);
    score("#full", "res") = hash();
    insert(0, 6);
    score("#none", "res") = hash();
    score("#twice", "res") = twice(7, 3);
}
