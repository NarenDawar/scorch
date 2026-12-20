# tricks: load-set constant holders for *= /= %=, matches ranges, add immediate, entry-guarded self-recursive loop tested at end
scoreboard players operation $n ref = #n bench
scoreboard players set $steps ref 0
execute unless score $n ref matches 1 run function ref:loop
scoreboard players operation #out bench = $steps ref
