# tricks: initial values written as literals, the hole index copied inside storage (p set from q) instead of through a score, early return when the place is found, final hash unrolled
scoreboard players set #a0 ref 3
scoreboard players set #a1 ref 10
scoreboard players set #a2 ref 1
scoreboard players set #a3 ref 8
scoreboard players set #a4 ref 15
scoreboard players set #a5 ref 6
scoreboard players set #a6 ref 13
scoreboard players set #a7 ref 4
scoreboard players set #a8 ref 11
scoreboard players set #a9 ref 2
scoreboard players set #a10 ref 9
scoreboard players set #a11 ref 0
scoreboard players set #a12 ref 7
scoreboard players set #a13 ref 14
scoreboard players set #a14 ref 5
scoreboard players set #a15 ref 12
scoreboard players set $i ref 1
function ref:outer
scoreboard players operation $h ref = #a0 ref
scoreboard players operation $h ref *= #3 ref
scoreboard players operation $h ref += #a1 ref
scoreboard players operation $h ref *= #3 ref
scoreboard players operation $h ref += #a2 ref
scoreboard players operation $h ref *= #3 ref
scoreboard players operation $h ref += #a3 ref
scoreboard players operation $h ref *= #3 ref
scoreboard players operation $h ref += #a4 ref
scoreboard players operation $h ref *= #3 ref
scoreboard players operation $h ref += #a5 ref
scoreboard players operation $h ref *= #3 ref
scoreboard players operation $h ref += #a6 ref
scoreboard players operation $h ref *= #3 ref
scoreboard players operation $h ref += #a7 ref
scoreboard players operation $h ref *= #3 ref
scoreboard players operation $h ref += #a8 ref
scoreboard players operation $h ref *= #3 ref
scoreboard players operation $h ref += #a9 ref
scoreboard players operation $h ref *= #3 ref
scoreboard players operation $h ref += #a10 ref
scoreboard players operation $h ref *= #3 ref
scoreboard players operation $h ref += #a11 ref
scoreboard players operation $h ref *= #3 ref
scoreboard players operation $h ref += #a12 ref
scoreboard players operation $h ref *= #3 ref
scoreboard players operation $h ref += #a13 ref
scoreboard players operation $h ref *= #3 ref
scoreboard players operation $h ref += #a14 ref
scoreboard players operation $h ref *= #3 ref
scoreboard players operation $h ref += #a15 ref
scoreboard players operation #out bench = $h ref
