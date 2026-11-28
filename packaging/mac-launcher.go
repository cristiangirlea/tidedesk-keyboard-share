//go:build darwin

package main

import (
	"log"
	"os"
	"path/filepath"
	"syscall"
)

func main() {
	self, err := os.Executable()
	if err != nil {
		log.Fatal(err)
	}
	contents := filepath.Dir(filepath.Dir(self))
	java := filepath.Join(contents, "PlugIns", "Runtime.jre", "Contents", "Home", "bin", "java")
	jar := filepath.Join(contents, "Resources", "keyboard-share.jar")
	err = syscall.Exec(java, []string{java, "-Xdock:name=TideDesk Keyboard Share", "-jar", jar}, os.Environ())
	log.Fatal(err)
}
