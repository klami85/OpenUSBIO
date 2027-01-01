EXTERN resolve_original:PROC
.const
name_I1_Calibrate db "I1_Calibrate",0
name_I1_GetButtonStatusD db "I1_GetButtonStatusD",0
name_I1_GetConnectionStatus db "I1_GetConnectionStatus",0
name_I1_GetDensities db "I1_GetDensities",0
name_I1_GetDensity db "I1_GetDensity",0
name_I1_GetGlobalOption db "I1_GetGlobalOption",0
name_I1_GetGlobalOptionD db "I1_GetGlobalOptionD",0
name_I1_GetNumberOfAvailableSamples db "I1_GetNumberOfAvailableSamples",0
name_I1_GetOptionD db "I1_GetOptionD",0
name_I1_GetSpectrum db "I1_GetSpectrum",0
name_I1_GetTriStimulus db "I1_GetTriStimulus",0
name_I1_PluginHandshake db "I1_PluginHandshake",0
name_I1_Private db "I1_Private",0
name_I1_RegisterDeviceEventHandler db "I1_RegisterDeviceEventHandler",0
name_I1_SetGlobalOption db "I1_SetGlobalOption",0
name_I1_SetOption db "I1_SetOption",0
name_I1_SetReferenceChartLine db "I1_SetReferenceChartLine",0
name_I1_SetSubstrate db "I1_SetSubstrate",0
name_I1_TriggerMeasurement db "I1_TriggerMeasurement",0
.code
; Preserve register arguments and leave stack arguments in their original positions.

forward_sdk MACRO entry, label_name
    LOCAL missing
entry PROC FRAME
    sub rsp, 136
    .allocstack 136
    .endprolog
    mov [rsp+32], rcx
    mov [rsp+40], rdx
    mov [rsp+48], r8
    mov [rsp+56], r9
    movdqu [rsp+64], xmm0
    movdqu [rsp+80], xmm1
    movdqu [rsp+96], xmm2
    movdqu [rsp+112], xmm3
    lea rcx, label_name
    call resolve_original
    mov rcx, [rsp+32]
    mov rdx, [rsp+40]
    mov r8, [rsp+48]
    mov r9, [rsp+56]
    movdqu xmm0, [rsp+64]
    movdqu xmm1, [rsp+80]
    movdqu xmm2, [rsp+96]
    movdqu xmm3, [rsp+112]
    test rax, rax
    jz missing
    add rsp, 136
    jmp rax
missing:
    mov eax, 12
    add rsp, 136
    ret
entry ENDP
ENDM

forward_sdk I1_Calibrate, name_I1_Calibrate
forward_sdk I1_GetButtonStatusD, name_I1_GetButtonStatusD
forward_sdk I1_GetConnectionStatus, name_I1_GetConnectionStatus
forward_sdk I1_GetDensities, name_I1_GetDensities
forward_sdk I1_GetDensity, name_I1_GetDensity
forward_sdk I1_GetGlobalOption, name_I1_GetGlobalOption
forward_sdk I1_GetGlobalOptionD, name_I1_GetGlobalOptionD
forward_sdk I1_GetNumberOfAvailableSamples, name_I1_GetNumberOfAvailableSamples
forward_sdk I1_GetOptionD, name_I1_GetOptionD
forward_sdk I1_GetSpectrum, name_I1_GetSpectrum
forward_sdk I1_GetTriStimulus, name_I1_GetTriStimulus
forward_sdk I1_PluginHandshake, name_I1_PluginHandshake
forward_sdk I1_Private, name_I1_Private
forward_sdk I1_RegisterDeviceEventHandler, name_I1_RegisterDeviceEventHandler
forward_sdk I1_SetGlobalOption, name_I1_SetGlobalOption
forward_sdk I1_SetOption, name_I1_SetOption
forward_sdk I1_SetReferenceChartLine, name_I1_SetReferenceChartLine
forward_sdk I1_SetSubstrate, name_I1_SetSubstrate
forward_sdk I1_TriggerMeasurement, name_I1_TriggerMeasurement
END
