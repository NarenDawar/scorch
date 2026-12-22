// Cases where reading an element straight from its user could go wrong.
// call: main
// expect: #same res = 14
// expect: #self res = 0
// expect: #bump res = 8
// expect: #ignored res = 21
// expect: #rsub res = 97
// expect: #reuse res = 5
// expect: #stale res = 3
// expect: #hidden res = 3
// expect: #cmp res = 101
// expect: #minmax res = 1
// expect: #copy res = 9

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
    run "scoreboard players set #i res 1";
    run "scoreboard players set #i2 res 1";
    run "scoreboard players set #out res 9";
}

var a: [int; 4];
var b: [int; 4];

export fn poke() {
    a[1] = 50;
}

export fn main() {
    let i = score("#i", "res");
    let i2 = score("#i2", "res");
    let out = score("#out", "res");

    // Same element on both sides, through two indexes.
    a[1] = 7;
    a[i] = a[i] + a[i2];
    score("#same", "res") = a[1];
    a[i] -= a[i2];
    score("#self", "res") = a[1];

    // In place with a run-time index; out of range changes nothing.
    a[0] = 5;
    a[2] = 6;
    a[3] = 10;
    a[i] = 8;
    a[i] += 1;
    a[i] -= 1;
    score("#bump", "res") = a[1];
    a[out] += 1;
    a[out] = a[out] * 3;
    score("#ignored", "res") = a[0] + a[2] + a[3];

    // The element is the right operand of a subtraction.
    a[1] = 3;
    score("#rsub", "res") = 100 - a[i];

    // The index dies in the instruction that reads the element.
    let k = score("#i", "res") + 1;
    b[2] = 4;
    score("#reuse", "res") = i + b[k];

    // A store or a command between the load and its use.
    let old = a[i];
    a[i2] = 40;
    score("#stale", "res") = old;
    a[1] = 3;
    let before = a[i];
    run "function t:poke";
    score("#hidden", "res") = before;

    // Conditions: in range, and out of range where the element reads as 0.
    var r = 0;
    a[0] = 1;
    a[1] = 2;
    if i >= 0 && i < 4 {
        if a[i] > a[0] {
            r += 1;
        }
        if a[i] < a[0] {
            r += 10;
        }
    }
    if a[out] < 1 {
        r += 100;
    }
    score("#cmp", "res") = r;

    // min/max must see 0 for an element out of range.
    score("#minmax", "res") = max(a[0], a[out]);

    // Element to element.
    b[3] = 9;
    a[i] = b[i + 2];
    score("#copy", "res") = a[1];
}
