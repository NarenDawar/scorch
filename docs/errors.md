# Scorch compiler diagnostics

Every diagnostic code emitted by the Scorch compiler.

| Code | Meaning | Example |
| --- | --- | --- |
| E0001 | Integer literal overflows 32 bits. | `let x = 4294967296;` |
| E0002 | Unterminated string/block comment or unknown string escape. | `run "unterminated` |
| E0003 | Unexpected character. | `let x = @;` |
| E0100 | Parse error: expected a token, unknown type, or invalid syntax. | `fn f() { let x = 1 }` |
| E0101 | Comparison operators cannot be chained. | `let x = a < b < c;` |
| E0102 | `score` and `test` arguments must be string literals. | `let x = score(x, "game");` |
| E0103 | Nesting is too deep (parser limit 256). | 300 nested parentheses in a function body |
| E0201 | Unknown name in an expression, place, or interpolation. | `fn f() { let x = nope; }` |
| E0202 | Duplicate top-level name, duplicate parameter, or declaration of a builtin name. | `fn f() {} fn f() {}` |
| E0203 | A `let` initializer has no value. | `fn g() {} fn f() { let x = g(); }` |
| E0204 | Assignment to an immutable binding, constant, or `for` variable. | `fn f() { let x = 1; x = 2; }` |
| E0205 | `break` or `continue` outside a loop. | `fn f() { break; }` |
| E0206 | Non-unit function can fall off the end without returning a value. | `fn f() -> int { let x = 1; }` |
| E0207 | Wrong number of arguments in a call. | `fn f() { let x = min(1); }` |
| E0208 | Integer literal out of range (`i32`). | `fn f() { let y = 2147483648; }` |
| E0209 | `#[tick]`/`#[load]` function cannot take parameters. | `#[tick] fn t(a: int) {}` |
| E0210 | `#[tick]`/`#[load]` function cannot have a return type. | `#[tick] fn t() -> int { return 1; }` |
| E0211 | Retired in milestone 3 (recursion is allowed). | `fn f() { f(); }` (accepted) |
| E0212 | Invalid or reserved export function name. | `export fn Bad() {}` |
| E0213 | Non-constant expression in a constant, or a constant cycle. | `fn f() -> int { return 1; } const X: int = f();` |
| E0214 | Newline inside a `run` or `test` string. | `fn f() { run "say a\nsay b"; }` |
| E0215 | Unknown function attribute. | `#[foo] fn f() {}` |
| E0216 | Invalid score holder or objective. | `fn f() { let x = score("#a b", "obj"); }` |
| E0217 | Interpolated name is not an `int`. | `fn f(b: bool) { run "say {b}"; }` |
| E0218 | Mismatched types (`let`, constant, assignment, return, call argument). | `fn f() -> int { return true; }` |
| E0219 | `if`/`while` condition must be `bool`. | `fn f() { if 1 { } }` |
| E0220 | Invalid operand types for an operator, compound assignment, or `for` bounds. | `fn f() { let x = 1 + true; }` |
| E0221 | Unknown function in a call. | `fn f() { nope(); }` |
| E0222 | Empty `test(...)` condition. | `fn f() { let b = test(""); }` |
| E0223 | Constant array index is out of range. | `var a: [int; 2]; fn f() -> int { return a[2]; }` |
| E0224 | Array size below 1, or more than 16384 elements in total. | `var a: [int; 0];` |
| E0225 | Array used without an index, or indexing something that is not an array. | `var a: [int; 2]; fn f() { let y = a; }` |
| E0301 | Invalid namespace passed to the CLI. | `scorch build . -o pack --ns Bad` |
