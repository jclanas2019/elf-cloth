# make ELF_CLOTH_DIR=../../../../dist/host && ./cloth_demo $(ELF_CLOTH_DIR)/skirt_rig.json
ELF_CLOTH_DIR ?= ../../../../dist/host
NATIVE_LIBS := $(shell cat $(ELF_CLOTH_DIR)/native-static-libs.txt)

cloth_demo: main.c
	$(CC) -O2 -std=c11 -Wall -I$(ELF_CLOTH_DIR)/include main.c $(ELF_CLOTH_DIR)/lib/libelf_cloth.a $(NATIVE_LIBS) -lm -o $@

clean:
	rm -f cloth_demo
