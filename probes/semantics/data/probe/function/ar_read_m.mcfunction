$scoreboard players operation ar_val probe = $a.g.$(i) probe
$execute if score $a.g.$(i) probe < $a.g.$(j) probe run scoreboard players set ar_lt probe 1
