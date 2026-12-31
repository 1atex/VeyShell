# VEYRA_FREEBSD_PROCESSES
export LC_ALL=C PATH=/sbin:/bin:/usr/sbin:/usr/bin
# comm deliberately excludes process arguments. Keep two bounded rankings
# from one ps snapshot so short-lived processes cannot appear twice.
ps -axww -o pid,ppid,state,pcpu,rss,pmem,user,comm | awk '
function top(group,value,   i,j) {
    if (count[group] == 64 && value <= score[group,64]) return
    i = count[group]
    if (i < 64) i = ++count[group]
    while (i > 1 && score[group,i-1] < value) {
        j = i-1
        score[group,i] = score[group,j]; rows[group,i] = rows[group,j]
        i--
    }
    score[group,i] = value; rows[group,i] = entry
}
# The kernel idle process accounts for unused CPU across all cores.
$2 == 0 && $8 == "idle" && NF == 8 { next }
$1 ~ /^[1-9][0-9]*$/ && $3 ~ /^[A-Za-z]/ && $4 ~ /^[0-9]+([.][0-9]+)?$/ && $5 ~ /^[0-9]+$/ && $6 ~ /^[0-9]+([.][0-9]+)?$/ && NF >= 8 {
    pid = $1; state = substr($3,1,1); cpu = $4 + 0; rss = $5 * 1024; pmem = $6; user = $7
    sub(/^[[:space:]]*[^ ]+ +[^ ]+ +[^ ]+ +[^ ]+ +[^ ]+ +[^ ]+ +[^ ]+ +/,"")
    gsub(/[[:cntrl:]]/," ")
    entry = sprintf("%s\t%s\t%.2f\t%.0f\t%s\t%s\t%s",pid,state,cpu,rss,substr($0,1,64),substr(user,1,64),pmem)
    top(1,cpu); top(2,rss)
}
END {
    for (g=1;g<=2;g++) for (i=1;i<=count[g];i++) {
        row = rows[g,i]
        if (!(row in seen)) { print row; seen[row]=1 }
    }
}'
