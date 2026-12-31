# Custom NSIS hook for Zeno Windows upgrades.
#
# electron-builder's stock uninstaller moves files from $INSTDIR into
# $PLUGINSDIR\old-install (under %TEMP%) with Rename when --updated is set.
# On Windows, Rename fails across drives (e.g. D:\Zeno vs %TEMP% on C:),
# causing silent upgrades on non-system drives to abort with exit code 2.

!macro customRemoveFiles
  ${if} ${isUpdated}
    StrCpy $R1 $INSTDIR 2
    StrCpy $R2 $PLUGINSDIR 2
    StrCpy $R3 $R1 1 1
    ${if} $R3 == ":"
    ${andIf} $R1 == $R2
      CreateDirectory "$PLUGINSDIR\old-install"

      Push ""
      Call un.atomicRMDir
      Pop $R0

      ${if} $R0 != 0
        DetailPrint "File is busy, aborting: $R0"

        # Attempt to restore previous directory
        Push ""
        Call un.restoreFiles
        Pop $R0

        Abort `Can't rename "$INSTDIR" to "$PLUGINSDIR\old-install".`
      ${endif}
    ${endif}
  ${endif}

  # Move out of $INSTDIR so it can be removed
  SetOutPath $TEMP
  ClearErrors
  # Remove all files (or remaining shallow directories from the block above)
  RMDir /r $INSTDIR

  ${if} ${isUpdated}
  ${andIf} ${FileExists} "$INSTDIR\${APP_EXECUTABLE_FILENAME}"
    Abort `Can't remove "$INSTDIR\${APP_EXECUTABLE_FILENAME}".`
  ${endif}
!macroend
