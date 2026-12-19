#!/bin/bash
# Scores a detector on plant.php, plant_vue.py or plant_ts.py output. Usage: recall.sh <planted dir> <command that takes a directory>
planted=$1; shift
for dir in "$planted"/*/; do
    total=$(ls "$dir" | grep -c '^m_')
    found=$("$@" "$dir" | awk '
        /^\[/ { group++; next }
        /^#/ { group++ }
        match($0, /[om]_[0-9]+\.(php|vue|ts)/) { f=substr($0,RSTART,RLENGTH); split(f,p,/[_.]/); seen[group","p[1]","p[2]]=1; ids[p[2]]; }
        END { for (i in ids) for (g=0; g<=group; g++) if ((g",o,"i) in seen && (g",m,"i) in seen) { n++; break } print n+0 }')
    printf "%-32s %3d / %3d  %3d%%\n" "$(basename "$dir")" "$found" "$total" $((found * 100 / total))
done
