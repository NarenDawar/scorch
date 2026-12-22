$scoreboard players operation #a$(p) ref = #a$(q) ref
data modify storage ref:s m.p set from storage ref:s m.q
execute if score $q ref matches 0 run return run scoreboard players operation #a0 ref = $key ref
scoreboard players remove $q ref 1
execute store result storage ref:s m.q int 1 run scoreboard players get $q ref
function ref:next with storage ref:s m
