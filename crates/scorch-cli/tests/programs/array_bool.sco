// call: main
// expect: #ok res = 1101

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
    run "scoreboard players set #i res 1";
}

var b: [bool; 4];

export fn main() {
    b[0] = true;
    b[1] = false;
    b[2] = true;
    b[3] = b[2] && !b[1];
    let i = score("#i", "res");
    var ok = 0;
    if b[2] {
        ok += 1;
    }
    if b[i] {
        ok += 10;
    }
    if !b[i] {
        ok += 100;
    }
    if b[2] && !b[i] {
        ok += 1000;
    }
    if b[i] && b[2] {
        ok += 10000;
    }
    score("#ok", "res") = ok;
}
