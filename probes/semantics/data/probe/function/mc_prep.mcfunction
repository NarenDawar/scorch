execute store result storage probe:s m.v int 1 run scoreboard players get #two probe
data modify storage probe:s neg set value {h:"mc_neg",v:-7}
data modify storage probe:s zero set value {h:"mc_zero",v:0}
data modify storage probe:s max set value {h:"mc_max",v:2147483647}
data modify storage probe:s min set value {h:"mc_min",v:-2147483648}
data modify storage probe:s hit set value {v:1}
data modify storage probe:s miss set value {v:5}
