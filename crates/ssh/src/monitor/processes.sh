# VEYRA_PROCESSES
export LC_ALL=C
hz=$(getconf CLK_TCK 2>/dev/null)
page=$(getconf PAGESIZE 2>/dev/null)
find /proc -maxdepth 1 -name '[0-9]*' -print | awk -v hz="$hz" -v page="$page" '
function top(group,value,   i,j) {
    if (count[group] == limit && value <= score[group,limit]) return
    i = count[group]
    if (i < limit) i = ++count[group]
    while (i > 1 && score[group,i-1] < value) {
        j = i-1
        score[group,i] = score[group,j]; rows[group,i] = rows[group,j]
        i--
    }
    score[group,i] = value; rows[group,i] = entry
}
function resident(path,   line,v) {
    if (page > 0) return stat[22] * page
    path = path "/status"
    while ((getline line < path) > 0) {
        if (line ~ /^VmRSS:/) { split(line,v); break }
    }
    close(path)
    return v[2]*1024
}
BEGIN {
    limit = 64
    if (hz <= 0) hz = 100
    if ((getline < "/proc/uptime") <= 0) exit 1
    ticks = $1*hz
}
/^\/proc\/[0-9]+$/ {
    file = $0 "/stat"
    ok = (getline line < file)
    close(file)
    if (ok <= 0 || !match(line,/^[0-9]+ \(.*\) /)) next
    name = substr(line,1,RLENGTH-2)
    if (split(substr(line,RLENGTH+1),stat) < 22) next
    sub(/^[0-9]+ \(/,"",name)
    gsub(/[[:cntrl:]]/," ",name)
    alive = ticks-stat[20]
    cpu = alive > 0 ? 100*(stat[12]+stat[13])/alive : 0
    rss = resident($0)
    entry = sprintf("%s\t%s\t%.2f\t%.0f\t%s",substr($0,7),stat[1],cpu,rss,substr(name,1,64))
    top(1,cpu); top(2,rss)
}
END {
    for (g=1;g<=2;g++) for (i=1;i<=count[g];i++) {
        row = rows[g,i]
        if (!(row in seen)) { print row; seen[row]=1 }
    }
}'
