// call: main
// expect: #read_neg res = 0
// expect: #read_n res = 0
// expect: #read_min res = 0
// expect: #sum res = 90

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
    run "scoreboard players set #neg res -1";
    run "scoreboard players set #n res 3";
    run "scoreboard players set #min res -2147483648";
}

var a: [int; 3];
var b: [int; 3];

export fn main() {
    a[0] = 11;
    a[1] = 22;
    a[2] = 33;
    b[0] = 7;
    b[1] = 8;
    b[2] = 9;
    let neg = score("#neg", "res");
    let n = score("#n", "res");
    let min = score("#min", "res");
    score("#read_neg", "res") = a[neg];
    score("#read_n", "res") = a[n];
    score("#read_min", "res") = a[min];
    a[neg] = 99;
    a[n] = 99;
    a[min] = 99;
    score("#sum", "res") = a[0] + a[1] + a[2] + b[0] + b[1] + b[2];
}
