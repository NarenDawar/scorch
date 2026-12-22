// call: main
// expect: #x res = 1

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
    run "scoreboard players set #same res 2";
    run "scoreboard players set #left res 0";
    run "scoreboard players set #right res 3";
    run "scoreboard players set #one res 1";
}

var a: [int; 5];

export fn main() {
    a[0] = 10;
    a[1] = 20;
    a[2] = 30;
    a[3] = 40;
    a[4] = 50;

    let same = score("#same", "res");
    let left = score("#left", "res");
    let right = score("#right", "res");

    let t = a[same];
    a[same] = a[same];
    a[same] = t;

    let u = a[left];
    a[left] = a[right];
    a[right] = u;

    let one = score("#one", "res");
    a[one] = 1;
    let x = a[one];
    score("#x", "res") = x;
}
