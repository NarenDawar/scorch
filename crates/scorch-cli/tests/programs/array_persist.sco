// call: first
// call: second
// expect: #seen res = 7
// expect: #after res = 8

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
    run "scoreboard players set #i res 0";
}

var a: [int; 2];

export fn first() {
    let i = score("#i", "res");
    a[i] = 7;
}

export fn second() {
    let i = score("#i", "res");
    let seen = a[i];
    score("#seen", "res") = seen;
    a[i] += 1;
    score("#after", "res") = a[i];
}
