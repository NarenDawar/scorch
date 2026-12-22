// The loop's own side of a branch falls through, so its condition is flipped. A raw
// test with several chained conditions cannot be flipped by its first word.
// stub: score #a t matches 1 if score #b t matches 1 = true
// call: main
// expect: #raw t = 6
// expect: #cmp t = 3
// expect: #both t = 3

var a: [int; 8];

#[load]
fn init() {
    run "scoreboard objectives add t dummy";
}

export fn main() {
    run "scoreboard players set #a t 1";
    run "scoreboard players set #b t 1";
    var n = 0;
    while n < 6 {
        if !test("score #a t matches 1 if score #b t matches 1") {
            break;
        }
        n += 1;
    }
    score("#raw", "t") = n;

    for i in 0..8 {
        a[i] = i * i;
    }
    var j = 7;
    while j >= 0 && a[j] > n {
        a[(j + 1) % 8] = a[j];
        j -= 1;
    }
    score("#cmp", "t") = j + 1;
    var k = 1;
    while k < 20 {
        if a[k] >= 9 {
            break;
        }
        k += 1;
        if a[k] > a[k + 1] && k > 8 {
            break;
        }
    }
    score("#both", "t") = k;
}
