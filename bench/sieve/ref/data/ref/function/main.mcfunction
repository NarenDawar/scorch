# tricks: one holder per element, macro functions that call themselves with a fresh index, the index stored once per pass, marks tested with unless ... matches 1 so unset means prime
scoreboard players set $count ref 0
scoreboard players set $i ref 2
data modify storage ref:s m set value {i:2}
function ref:outer with storage ref:s m
scoreboard players operation #out bench = $count ref
