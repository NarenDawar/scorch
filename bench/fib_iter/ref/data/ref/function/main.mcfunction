# tricks: direct score condition, add immediate, in-place fib update, entry-guarded self-recursive loop tested at end
scoreboard players set $a ref 0
scoreboard players set $b ref 1
scoreboard players set $i ref 0
execute if score $i ref < #n bench run function ref:loop
scoreboard players operation #out bench = $a ref
