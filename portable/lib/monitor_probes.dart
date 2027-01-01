// The portable build is standalone. Keep the four read-only probes identical
// to crates/ssh/src/monitor/*.sh (checked in monitor_test.dart).
// The script is passed over stdin to /bin/sh, including on csh accounts.

const linuxMetrics = r'''
# VEYRA_METRICS
export LC_ALL=C
df -Pk / 2>/dev/null | awk '
FILENAME == "/proc/uptime" { up = $1; next }
FILENAME == "/proc/loadavg" { l1 = $1; l5 = $2; l15 = $3; next }
$1 == "cpu" { busy = $2+$3+$4+$7+$8+$9; total = busy+$5+$6; next }
/^cpu[0-9]+ / { cores++; next }
$1 == "MemTotal:" { mem = $2 }
$1 == "MemAvailable:" { available = $2; have = 1 }
$1 == "MemFree:" || $1 == "Buffers:" || $1 == "Cached:" || $1 == "SReclaimable:" { free_kb += $2 }
$1 == "Shmem:" { free_kb -= $2 }
$1 == "SwapTotal:" { swap = $2 }
$1 == "SwapFree:" { swapfree = $2 }
FILENAME == "-" && NF >= 6 && $NF == "/" { disk = $(NF-4); used = $(NF-3) }
END {
    if (!up || !cores || !total || !mem) exit 1
    if (!have) available = free_kb < 0 ? 0 : (free_kb > mem ? mem : free_kb)
    while ((getline < "/proc/net/dev") > 0) {
        row = $0
        if (!sub(/^ *[^:]+: */, "", row)) continue
        net = 1
        if (/^ *lo:/) continue
        if (split(row,a) >= 16) { rx += a[1]; tx += a[9] }
    }
    while ((getline < "/proc/diskstats") > 0) {
        if ($3 !~ /^((sd|hd|vd|xvd)[a-z]+|nvme[0-9]+n[0-9]+|mmcblk[0-9]+|pmem[0-9]+)$/) continue
        io = 1; rd += $6; wr += $10
    }
    printf "V1 %.2f %d %.2f %.2f %.2f %.0f %.0f", up,cores,l1,l5,l15,busy,total
    printf " %.0f %.0f %.0f %.0f %.0f %.0f", mem*1024,available*1024,swap*1024,swapfree*1024,disk*1024,used*1024
    printf " %.0f %.0f %.0f %.0f\n", net?rx: -1,net?tx: -1,io?rd*512: -1,io?wr*512: -1
}' /proc/uptime /proc/loadavg /proc/stat /proc/meminfo -
''';

const bsdMetrics = r'''
# VEYRA_FREEBSD_METRICS
# Use the same V1 counters and byte units as the Linux probe, without procfs.
export LC_ALL=C PATH=/sbin:/bin:/usr/sbin:/usr/bin
{
    date +%s.%N
    sysctl kern.boottime hw.ncpu vm.loadavg kern.cp_time hw.physmem \
        vm.stats.vm.v_page_size vm.stats.vm.v_free_count vm.stats.vm.v_inactive_count
    echo @swap
    swapinfo -k
    echo @root
    df -kP /
    echo @net
    netstat -ibnW
    echo @io
    iostat -Ix
} 2>/dev/null | awk '
NR == 1 { now = $1 + 0; next }
/^@/ { section = $1; next }
!section && $1 == "kern.boottime:" && $3 == "sec" { boot = $5 + $8 / 1000000 }
!section && $1 == "hw.ncpu:" { cores = $2 }
!section && $1 == "vm.loadavg:" && $2 == "{" && NF >= 6 {
    l1 = $3; l5 = $4; l15 = $5; have_load = 1
}
!section && $1 == "kern.cp_time:" && NF == 6 {
    busy = $2 + $3 + $4 + $5
    total = busy + $6
}
!section && $1 == "hw.physmem:" { mem = $2 }
!section && $1 == "vm.stats.vm.v_page_size:" { page = $2 }
!section && $1 == "vm.stats.vm.v_free_count:" { free_pages = $2; have_free = 1 }
!section && $1 == "vm.stats.vm.v_inactive_count:" { inactive = $2; have_inactive = 1 }
section == "@swap" && $1 != "Total" && $2 ~ /^[0-9]+$/ && $4 ~ /^[0-9]+$/ {
    swap += $2; swapfree += $4
}
section == "@root" && NF >= 6 && $NF == "/" {
    disk = $(NF-4); used = $(NF-3)
}
# The link row includes all addresses. Count from the right because point-to-point
# interfaces can have a blank link address. Ignore per-address rows and loopback.
section == "@net" && $1 == "Name" {
    for (i = 1; i <= NF; i++) {
        if ($i == "Ibytes") ib = NF - i + 1
        if ($i == "Obytes") ob = NF - i + 1
    }
}
section == "@net" && $3 ~ /^<Link#[0-9]+>$/ && $1 !~ /^lo[0-9]+\*?$/ && ib && ob && NF >= ib + 2 {
    inbytes = $(NF-ib+1); outbytes = $(NF-ob+1)
    if (inbytes ~ /^[0-9]+$/ && outbytes ~ /^[0-9]+$/) {
        rx += inbytes; tx += outbytes; net = 1
    }
}
# -I selects cumulative KiB, not the default since-boot average in KiB/s.
section == "@io" && $1 == "device" { totals = ($4 == "kr/i" && $5 == "kw/i"); next }
section == "@io" && totals && $4 ~ /^[0-9]+([.][0-9]+)?$/ && $5 ~ /^[0-9]+([.][0-9]+)?$/ {
    rd += $4; wr += $5; io = 1
}
END {
    if (!boot || now <= boot || !cores || !total || !mem || !page || !have_free || !have_inactive || !have_load) exit 1
    available = (free_pages + inactive) * page
    if (available > mem) available = mem
    printf "V1 %.2f %d %.2f %.2f %.2f %.0f %.0f", now-boot,cores,l1,l5,l15,busy,total
    printf " %.0f %.0f %.0f %.0f %.0f %.0f", mem,available,swap*1024,swapfree*1024,disk*1024,used*1024
    printf " %.0f %.0f %.0f %.0f\n", net?rx: -1,net?tx: -1,io?rd*1024: -1,io?wr*1024: -1
}'
''';

const linuxProcesses = r'''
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
''';

const bsdProcesses = r'''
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
''';
