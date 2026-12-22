// call: main
// expect: #x res = 1
// expect: #same_el res = 30
// expect: #l res = 40
// expect: #r res = 10

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
    run "scoreboard players set #same res 2";
    run "scoreboard players set #same2 res 2";
    run "scoreboard players set #left res 0";
    run "scoreboard players set #right res 3";
    run "scoreboard players set #one res 1";
    run "scoreboard players set #one2 res 1";
}

var a: [int; 5];

export fn main() {
    a[0] = 10;
    a[1] = 20;
    a[2] = 30;
    a[3] = 40;
    a[4] = 50;

    let same = score("#same", "res");
    let same2 = score("#same2", "res");
    let left = score("#left", "res");
    let right = score("#right", "res");

    let t = a[same];
    a[same] = a[same2];
    a[same2] = t;
    score("#same_el", "res") = a[same];

    let u = a[left];
    a[left] = a[right];
    a[right] = u;
    score("#l", "res") = a[left];
    score("#r", "res") = a[right];

    let one = score("#one", "res");
    let one2 = score("#one2", "res");
    a[one] = 1;
    let x = a[one2];
    score("#x", "res") = x;
}
