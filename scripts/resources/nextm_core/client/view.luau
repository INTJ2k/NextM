-- V: the first person, and back. The view is the game program's own; the platform presses its key for it.
on("tick", function()
	if type(input.first_person) ~= "function" or not NextM.player or not Page.settings or Page.isOpen() then
		return
	end
	if type(IsTitleOverlayOpen) == "function" and IsTitleOverlayOpen() == true then
		return
	end
	local key = Page.settings.keys.view
	if key and key ~= "" and input.pressed(key) then
		input.first_person()
	end
end)
