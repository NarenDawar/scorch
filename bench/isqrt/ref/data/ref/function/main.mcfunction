# tricks: load-set constant holder for /=, matches range, return run early exit, add immediate, entry-guarded self-recursive loop tested at end
scoreboard players operation $n ref = #n bench
execute if score $n ref matches ..1 run return run scoreboard players operation #out bench = $n ref
scoreboard players operation $x ref = $n ref
scoreboard players operation $y ref = $x ref
scoreboard players add $y ref 1
scoreboard players operation $y ref /= $two ref
execute if score $y ref < $x ref run function ref:loop
scoreboard players operation #out bench = $x ref
