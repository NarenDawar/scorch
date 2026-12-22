# tricks: macro loops that call themselves, one index store per pass, add 1 straight on the bin (unset counts as 0), final hash unrolled
scoreboard players operation $x ref = #n bench
scoreboard players set $i ref 0
data modify storage ref:s m set value {i:0}
function ref:fill with storage ref:s m
scoreboard players set $i ref 0
data modify storage ref:s m.i set value 0
function ref:count with storage ref:s m
scoreboard players operation $h ref = #b0 ref
scoreboard players operation $h ref *= #5 ref
scoreboard players operation $h ref += #b1 ref
scoreboard players operation $h ref *= #5 ref
scoreboard players operation $h ref += #b2 ref
scoreboard players operation $h ref *= #5 ref
scoreboard players operation $h ref += #b3 ref
scoreboard players operation $h ref *= #5 ref
scoreboard players operation $h ref += #b4 ref
scoreboard players operation $h ref *= #5 ref
scoreboard players operation $h ref += #b5 ref
scoreboard players operation $h ref *= #5 ref
scoreboard players operation $h ref += #b6 ref
scoreboard players operation $h ref *= #5 ref
scoreboard players operation $h ref += #b7 ref
scoreboard players operation #out bench = $h ref
