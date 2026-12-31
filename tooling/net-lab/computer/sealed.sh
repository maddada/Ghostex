#!/bin/sh
# Turns this process into a computer of its own: it sees the lab's folder ($1, as /mnt/lab) and the Ghostex programs ($2,
# as /mnt/bin), and none of the real home folder, data, sockets or settings of the person running the lab.
set -eu
lab=$1 programs=$2
if [ "$(awk '{ print $2 }' /proc/self/uid_map)" = 0 ]; then
  echo "sealed.sh hides folders: it only runs in a user namespace of its own." >&2
  exit 1
fi
mkdir -p "$lab/home/.ssh" "$lab/home/.local/bin" "$lab/out" "$lab/projects/bakery"
printf 'root:x:0:0::/root:/bin/sh\nnobody:x:65534:65534::/:/bin/false\nlab:x:%s:%s:Lab:/home/lab:/bin/bash\n' "$3" "$3" > "$lab/passwd"
mount -t tmpfs tmpfs /mnt
mkdir /mnt/lab /mnt/bin
mount --bind "$lab" /mnt/lab
mount --bind "$programs" /mnt/bin
mount --bind "$lab/passwd" /etc/passwd
# No group "tty": sshd would give each terminal to it, which no group from outside allows here, and end the connection.
printf 'root:x:0:\nlab:x:%s:\n' "$3" > "$lab/group"
mount --bind "$lab/group" /etc/group
# With a file /mnt/lab/mac this computer says it is a Mac, whichever shell asks.
cp /usr/bin/uname "$lab/uname.real"
printf '#!/bin/sh\n[ "$*" = -s ] && [ -e /mnt/lab/mac ] && exec echo Darwin\nexec /mnt/lab/uname.real "$@"\n' > "$lab/uname"
chmod 755 "$lab/uname"
mount --bind "$lab/uname" /usr/bin/uname
for hidden in /home /data /srv /media /opt /tmp /var/tmp /run/user /dev/shm; do
  if [ -d $hidden ]; then mount -t tmpfs tmpfs $hidden; fi
done
mkdir -p /home/lab /run/user /opt/ghostex/gxserver/bin
# Where an installed Ghostex keeps them: a login that finds this computer's own /usr/bin/ghostex gets the lab's programs.
mount --bind /mnt/bin /opt/ghostex/gxserver/bin
chmod 1777 /tmp
mount --bind /mnt/lab/home /home/lab
exec unshare -U --map-user="$3" --map-group="$3" env -i HOME=/home/lab USER=lab LOGNAME=lab SHELL=/bin/bash LANG=C.UTF-8 \
  PATH=/home/lab/.local/bin:/usr/local/bin:/usr/bin:/bin sleep infinity
