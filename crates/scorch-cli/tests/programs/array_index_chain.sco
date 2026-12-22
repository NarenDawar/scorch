// call: main
// expect: #y res = 3
// expect: #iout res = 0

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
    run "scoreboard players set #start res 2";
}

var a: [int; 4];

export fn main() {
    a[0] = 3;
    a[1] = 1;
    a[2] = 0;
    a[3] = 2;
    var i = score("#start", "res");
    let y = a[a[i]];
    score("#y", "res") = y;
    i = a[i];
    a[i] = 1;
    score("#iout", "res") = i;
}
