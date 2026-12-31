# Aggregate peers here so only counts cross the monitoring channel.
export LC_ALL=C PATH=/sbin:/bin:/usr/sbin:/usr/bin
{ netstat -anW -p tcp && echo DONE; } | awk '
$1 == "DONE" { done=1 }
$1 ~ /^tcp[46]+$/ && $4 ~ /[.][0-9]+$/ {
    port=$4; sub(/^.*[.]/,"",port)
    if ($6 == "LISTEN") listen[port]=1
    if ($6 == "ESTABLISHED") {
        peer=$5; sub(/[.][0-9]+$/,"",peer)
        conns[port]++
        if (!seen[port,peer]++) peers[port]++
    }
}
END {
    if (!done) exit 1
    for (p in listen) print p,conns[p]+0,peers[p]+0
}'
