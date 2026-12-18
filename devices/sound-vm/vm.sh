# Virtual PCs for testing sound. Use: . tools/env.sh; . devices/sound-vm/vm.sh
# Their sound goes to files. No real sound card, drive or network is ever used.

mkdir -p "$CHOS_BUILD"
vm=$(mktemp -d "$CHOS_BUILD/sound.XXXXXX")
trap 'rm -rf "$vm"' EXIT

make_start_disk() { # the test program
    truncate -s $((18 * 1048576)) "$vm/startup.img"
    sgdisk -n 1:2048:+16M -t 1:ef00 "$vm/startup.img" > /dev/null
    mformat -i "$vm/startup.img@@1048576" -T 32768 ::
    mmd -i "$vm/startup.img@@1048576" ::/EFI ::/EFI/BOOT
    mcopy -i "$vm/startup.img@@1048576" "$1" ::/EFI/BOOT/BOOTX64.EFI
}

# A pretend sound card for the recording test: what the virtual PC plays goes to
# one file and what it records comes from another. The virtual PC's own driver
# for files (wav) cannot record. Nothing here names a real sound card, because
# this replaces the PC's own settings.
make_pretend_card() { # folder
    cat > "$1/card.conf" <<- END
	pcm.!default { type null }
	ctl.!default { type null }
	pcm.pretend {
	    type file
	    slave.pcm { type null }
	    file "$1/out.raw"
	    infile "$1/in.raw"
	    format "raw"
	}
	END
    # 1,234 Hz on the left and 777 Hz on the right, for ten seconds.
    python3 - "$1/in.raw" <<- 'END'
	import math, struct, sys
	wave = lambda hertz, i: math.sin(2 * math.pi * hertz * i / 48000)
	with open(sys.argv[1], "wb") as out:
	    for i in range(480000):
	        out.write(struct.pack("<hh", round(10000 * wave(1234, i)), round(5000 * wave(777, i))))
	END
}

# Starts a PC, waits for it, and gives QEMU's exit code. Its files end up in the
# folder: serial.log, and out.wav or out.raw.
start_pc() { # folder, test, sound devices...
    local pc=$1 test=$2 format=out.frequency=48000,out.channels=2,out.format=s16 sound=()
    shift 2
    mkdir -p "$pc"
    cp --sparse=always "$vm/startup.img" /usr/share/OVMF/OVMF_VARS_4M.fd "$pc"
    if [ "$test" = record ]; then
        make_pretend_card "$pc"
        export ALSA_CONFIG_PATH="$pc/card.conf"
        sound=(-audiodev "alsa,id=sound,in.dev=pretend,out.dev=pretend,$format,${format//out./in.}")
    else
        sound=(-audiodev "wav,id=sound,path=$pc/out.wav,$format")
    fi
    timeout -k 2 25 qemu-system-x86_64 -machine q35,accel=kvm:tcg -m 256M -display none -no-reboot \
        -nodefaults -nic none -cpu max \
        -drive if=pflash,format=raw,unit=0,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd \
        -drive if=pflash,format=raw,unit=1,file="$pc/OVMF_VARS_4M.fd" \
        -drive if=none,id=startup,format=raw,file="$pc/startup.img" -device ide-hd,drive=startup,bootindex=0 \
        -device isa-debug-exit,iobase=0xf4,iosize=0x04 -serial file:"$pc/serial.log" \
        -fw_cfg name=opt/chos/test,string="$test" "${sound[@]}" "$@"
}
