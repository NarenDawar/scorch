// call: main
// expect: #add res = 10
// expect: #sub res = -3
// expect: #mul res = 42
// expect: #div1 res = -4
// expect: #div2 res = -4
// expect: #mod1 res = 1
// expect: #mod2 res = -1
// expect: #min res = 5
// expect: #max res = 9
// expect: #neg res = -42
// expect: #minint res = -2147483648
// expect: #wrap res = -2147483648
// expect: #mulwrap res = 0
// expect: #divzero res = 5
// expect: #modzero res = 5

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

export fn main() {
    score("#add", "res") = 7 + 3;
    score("#sub", "res") = 7 - 10;
    score("#mul", "res") = 6 * 7;
    // Q1: floor division and floor modulo.
    score("#div1", "res") = -7 / 2;
    score("#div2", "res") = 7 / -2;
    score("#mod1", "res") = -7 % 2;
    score("#mod2", "res") = 7 % -2;
    score("#min", "res") = min(5, 9);
    score("#max", "res") = max(5, 9);
    score("#neg", "res") = -(40 + 2);
    score("#minint", "res") = -2147483648;
    // Q4: 32-bit wrapping.
    score("#wrap", "res") = 2147483647 + 1;
    score("#mulwrap", "res") = 65536 * 65536;
    // Q2: division/modulo by zero leave the left operand unchanged.
    score("#divzero", "res") = 5 / 0;
    score("#modzero", "res") = 5 % 0;
}
