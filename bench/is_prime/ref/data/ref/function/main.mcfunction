# tricks: matches range, return run early exits, add immediate, entry-guarded self-recursive loop tested at end
scoreboard players operation $n ref = #n bench
execute if score $n ref matches ..1 run return run scoreboard players set #out bench 0
scoreboard players set #out bench 1
scoreboard players set $d ref 2
scoreboard players set $sq ref 4
execute if score $sq ref <= $n ref run function ref:loop
