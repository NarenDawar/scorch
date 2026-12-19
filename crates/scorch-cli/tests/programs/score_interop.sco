// call: main
// expect: #out user = 42
// expect: #res res = 74
// expect: #chk res = 10
// expect: #zero res = 0

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

export fn main() {
    run "scoreboard objectives add user dummy";
    run "scoreboard players set #in user 37";
    let v = score("#in", "user");
    score("#out", "user") = v + 5;
    score("#res", "res") = score("#in", "user") * 2;
    score("#in", "user") = 10;
    score("#chk", "res") = score("#in", "user");
    // Q11: reading an unset holder yields 0.
    score("#zero", "res") = score("#unset", "user");
}
