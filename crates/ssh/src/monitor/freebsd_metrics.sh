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
