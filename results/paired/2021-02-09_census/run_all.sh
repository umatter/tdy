#!/bin/sh
# Re-runs every query and comparison of this case from the locks as they stand (no fitting).
# Usage: sh run_all.sh   (from this folder)
T=/home/umatter/tools/tdy/target/release/tdy
S=/home/umatter/tools/tdy/corpus/90_supplemental/tidytuesday/source/data/2021/2021-02-09
for t in income_limits income_mean income_aggregate income_distribution student_debt retirement home_owner lifetime_earn lifetime_wealth race_wealth income_time; do
  echo "=== $t"
  "$T" query -f "$(cat $t.sql)" -o $t.out.csv || exit 1
  python3 -P compare_$t.py "$S/$t.csv" $t.out.csv
done
