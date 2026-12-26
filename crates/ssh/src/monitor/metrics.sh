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
